package com.sector0.client.model;

import com.sector0.client.Sector0ClientMod;
import com.sector0.client.model.GeoModel.BakedQuad;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.List;
import java.util.Objects;
import java.util.concurrent.ConcurrentHashMap;
import java.util.regex.Pattern;
import net.minecraft.resources.Identifier;

/**
 * Lazy thread-safe classpath cache for packaged vehicle {@code .sector0.json}, {@code .geo.json},
 * baked track link quads, and texture {@link Identifier}.
 */
public final class VehicleAssetRegistry {
	private static final Pattern SAFE_ID = Pattern.compile("[a-z0-9_.-]+");
	private final ConcurrentHashMap<String, VehicleAssets> cache = new ConcurrentHashMap<>();

	public record VehicleAssets(
		VehicleSpec spec,
		GeoModel geo,
		List<BakedQuad> leftLinkQuads,
		List<BakedQuad> rightLinkQuads,
		Identifier textureId
	) {
		public VehicleAssets {
			spec = Objects.requireNonNull(spec, "spec");
			geo = Objects.requireNonNull(geo, "geo");
			leftLinkQuads = List.copyOf(Objects.requireNonNull(leftLinkQuads, "leftLinkQuads"));
			rightLinkQuads = List.copyOf(Objects.requireNonNull(rightLinkQuads, "rightLinkQuads"));
			textureId = Objects.requireNonNull(textureId, "textureId");
		}
	}

	public VehicleAssets get(String specId) {
		Objects.requireNonNull(specId, "specId");
		if (!SAFE_ID.matcher(specId).matches() || specId.contains("..")) {
			throw new IllegalArgumentException("invalid specId: " + specId);
		}
		return cache.computeIfAbsent(specId, VehicleAssetRegistry::loadFromClasspath);
	}

	public void put(String specId, VehicleAssets assets) {
		Objects.requireNonNull(specId, "specId");
		Objects.requireNonNull(assets, "assets");
		if (!SAFE_ID.matcher(specId).matches() || specId.contains("..")) {
			throw new IllegalArgumentException("invalid specId: " + specId);
		}
		cache.put(specId, assets);
	}

	private static VehicleAssets loadFromClasspath(String specId) {
		String base = "/assets/" + Sector0ClientMod.MOD_ID + "/vehicles/" + specId + "/" + specId;
		VehicleSpec spec = VehicleSpecLoader.parse(readUtf8(base + ".sector0.json"));
		GeoModel geo = GeoModelLoader.parse(readUtf8(base + ".geo.json"));
		List<BakedQuad> leftQuads = spec.tracksLeft() != null
			? GeoModelLoader.bakeBoxQuads(
				spec.tracksLeft().link().size(),
				spec.tracksLeft().link().uvOrigin(),
				spec.tracksLeft().link().uvSize(),
				geo.textureWidth(),
				geo.textureHeight()
			)
			: List.of();
		List<BakedQuad> rightQuads = spec.tracksRight() != null
			? GeoModelLoader.bakeBoxQuads(
				spec.tracksRight().link().size(),
				spec.tracksRight().link().uvOrigin(),
				spec.tracksRight().link().uvSize(),
				geo.textureWidth(),
				geo.textureHeight()
			)
			: List.of();
		Identifier textureId = Identifier.fromNamespaceAndPath(
			Sector0ClientMod.MOD_ID,
			"vehicles/" + specId + "/" + specId + ".png"
		);
		return new VehicleAssets(spec, geo, leftQuads, rightQuads, textureId);
	}

	private static String readUtf8(String resourcePath) {
		try (InputStream in = VehicleAssetRegistry.class.getResourceAsStream(resourcePath)) {
			if (in == null) {
				throw new IllegalArgumentException("missing vehicle asset resource: " + resourcePath);
			}
			return new String(in.readAllBytes(), StandardCharsets.UTF_8);
		} catch (IOException ex) {
			throw new IllegalStateException("failed to read vehicle asset resource: " + resourcePath, ex);
		}
	}
}

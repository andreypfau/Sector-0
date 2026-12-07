package com.sector0.client.model;

import com.google.gson.JsonArray;
import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.DecoCubeInfo;
import com.sector0.client.model.GeoModel.GeoBone;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Objects;
import org.joml.Quaternionf;
import org.joml.Vector3f;

/**
 * Parses Bedrock {@code .geo.json} geometry and bakes cube faces with X-reflection-ready CCW winding.
 * Mirrors {@code crates/sector0_data/src/geo.rs}.
 */
public final class GeoModelLoader {
	private enum Face {
		NORTH(0, 0, -1),
		SOUTH(0, 0, 1),
		EAST(-1, 0, 0),
		WEST(1, 0, 0),
		UP(0, 1, 0),
		DOWN(0, -1, 0);

		final float nx;
		final float ny;
		final float nz;

		Face(float nx, float ny, float nz) {
			this.nx = nx;
			this.ny = ny;
			this.nz = nz;
		}
	}

	private GeoModelLoader() {
	}

	public static Quaternionf bedrockRotationToQuat(float rxDeg, float ryDeg, float rzDeg) {
		return new Quaternionf().rotationZYX(
			(float) Math.toRadians(-rzDeg),
			(float) Math.toRadians(ryDeg),
			(float) Math.toRadians(-rxDeg)
		);
	}

	public static GeoModel parse(String json) {
		Objects.requireNonNull(json, "json");
		JsonObject root = JsonParser.parseString(json).getAsJsonObject();
		String formatVersion = reqStr(root, "format_version");
		JsonArray geomArray = reqArray(root, "minecraft:geometry");
		if (geomArray.isEmpty()) {
			throw new IllegalArgumentException("minecraft:geometry array is empty");
		}
		JsonObject geom = geomArray.get(0).getAsJsonObject();
		JsonObject desc = reqObj(geom, "description");
		String identifier = reqStr(desc, "identifier");
		int texWidth = desc.get("texture_width").getAsInt();
		int texHeight = desc.get("texture_height").getAsInt();
		if (texWidth <= 0 || texHeight <= 0) {
			throw new IllegalArgumentException("texture dimensions must be positive");
		}

		List<GeoBone> bones = new ArrayList<>();
		List<DecoCubeInfo> decoCubes = new ArrayList<>();
		if (geom.has("bones") && geom.get("bones").isJsonArray()) {
			for (JsonElement boneEl : geom.getAsJsonArray("bones")) {
				bones.add(parseBone(boneEl.getAsJsonObject(), texWidth, texHeight, decoCubes));
			}
		}
		return new GeoModel(formatVersion, identifier, texWidth, texHeight, bones, decoCubes);
	}

	/**
	 * Deterministic predicate matching breakable exterior decorative cubes.
	 * Mirrors {@code sector0_data::geo::is_destructible_deco_cube} bit-for-bit.
	 */
	public static boolean isDestructibleDecoCube(String boneName, float[] origin, float[] size) {
		if (boneName == null || origin == null || size == null || origin.length < 3 || size.length < 3) {
			return false;
		}
		String lower = boneName.toLowerCase(Locale.ROOT);
		if (lower.contains("wheel")
			|| lower.contains("track")
			|| lower.contains("idler")
			|| lower.contains("sprocket")
			|| lower.contains("barrel")
			|| lower.contains("rcws")
			|| lower.contains("steering_wheel")
			|| lower.startsWith("door_")
			|| lower.startsWith("radio_")) {
			return false;
		}
		float sx = Math.abs(size[0]);
		float sy = Math.abs(size[1]);
		float sz = Math.abs(size[2]);
		if (Math.max(sx, Math.max(sy, sz)) < 0.25f) {
			return false;
		}
		boolean boneDeco = lower.contains("rack")
			|| lower.contains("stowage")
			|| lower.contains("smoke_")
			|| lower.contains("cage")
			|| lower.contains("basket")
			|| lower.contains("antenna")
			|| lower.contains("spare")
			|| lower.contains("fuel_drum")
			|| lower.contains("louver")
			|| lower.contains("fender");
		boolean whipAntenna = Math.max(sx, sz) <= 1.25f && sy >= 5.0f;
		boolean rearLouver = lower.equals("hull_rear")
			&& sx >= 4.0f && sy <= 0.95f && sz <= 1.6f && (origin[2] + sz) > 63.5f;
		return boneDeco || whipAntenna || rearLouver;
	}

	/**
	 * Bakes a single centered cuboid ({@code [-size/2 .. +size/2]}) using one UV rectangle across all 6 faces,
	 * used for instanced track links defined by {@code TrackLinkDef}.
	 */
	public static List<BakedQuad> bakeBoxQuads(
		float[] size,
		float[] uvOrigin,
		float[] uvSize,
		int textureWidth,
		int textureHeight
	) {
		checkVec(size, 3, "size");
		checkVec(uvOrigin, 2, "uvOrigin");
		checkVec(uvSize, 2, "uvSize");
		if (textureWidth <= 0 || textureHeight <= 0) {
			throw new IllegalArgumentException("texture dimensions must be positive");
		}
		float hx = size[0] * 0.5f;
		float hy = size[1] * 0.5f;
		float hz = size[2] * 0.5f;
		float u0 = uvOrigin[0] / textureWidth;
		float v0 = uvOrigin[1] / textureHeight;
		float u1 = (uvOrigin[0] + uvSize[0]) / textureWidth;
		float v1 = (uvOrigin[1] + uvSize[1]) / textureHeight;

		List<BakedQuad> quads = new ArrayList<>(6);
		for (Face face : Face.values()) {
			quads.add(bakeFaceQuad(face, -hx, -hy, -hz, hx, hy, hz, u0, v0, u1, v1, null, null, -1));
		}
		return List.copyOf(quads);
	}

	private static GeoBone parseBone(JsonObject obj, int texWidth, int texHeight, List<DecoCubeInfo> decoCubes) {
		String name = reqStr(obj, "name");
		String parent = optStr(obj, "parent");
		float[] pivot = optVec3(obj, "pivot", new float[3], "bone `" + name + "` pivot");
		float[] rotation = optVec3(obj, "rotation", new float[3], "bone `" + name + "` rotation");
		Quaternionf restQuat = bedrockRotationToQuat(rotation[0], rotation[1], rotation[2]);

		List<BakedQuad> quads = new ArrayList<>();
		int cubeCount = 0;
		if (obj.has("cubes") && obj.get("cubes").isJsonArray()) {
			JsonArray cubesArr = obj.getAsJsonArray("cubes");
			cubeCount = cubesArr.size();
			for (JsonElement cubeEl : cubesArr) {
				bakeCube(cubeEl.getAsJsonObject(), name, pivot, texWidth, texHeight, quads, decoCubes);
			}
		}
		return new GeoBone(name, parent, pivot, rotation, restQuat, cubeCount, quads);
	}

	private static void bakeCube(
		JsonObject cube,
		String boneName,
		float[] bonePivot,
		int texWidth,
		int texHeight,
		List<BakedQuad> out,
		List<DecoCubeInfo> decoCubes
	) {
		float[] origin = reqVec3(cube, "origin", "cube in `" + boneName + "` origin");
		float[] size = reqVec3(cube, "size", "cube in `" + boneName + "` size");
		float inflate = cube.has("inflate") && !cube.get("inflate").isJsonNull()
			? finite(cube.get("inflate").getAsFloat(), "inflate")
			: 0.0f;
		boolean mirror = cube.has("mirror") && !cube.get("mirror").isJsonNull()
			&& cube.get("mirror").getAsBoolean();
		float[] cubePivot = cube.has("pivot") && !cube.get("pivot").isJsonNull()
			? reqVec3(cube, "pivot", "cube in `" + boneName + "` pivot")
			: bonePivot;
		Quaternionf cubeRot = null;
		if (cube.has("rotation") && !cube.get("rotation").isJsonNull()) {
			float[] r = reqVec3(cube, "rotation", "cube in `" + boneName + "` rotation");
			if (r[0] != 0.0f || r[1] != 0.0f || r[2] != 0.0f) {
				cubeRot = bedrockRotationToQuat(r[0], r[1], r[2]);
			}
		}

		int decoBit = -1;
		if (decoCubes.size() < 64 && isDestructibleDecoCube(boneName, origin, size)) {
			decoBit = decoCubes.size();
			float cx = origin[0] + size[0] * 0.5f;
			float cy = origin[1] + size[1] * 0.5f;
			float cz = origin[2] + size[2] * 0.5f;
			if (cubeRot != null) {
				Vector3f c = new Vector3f(cx - cubePivot[0], cy - cubePivot[1], cz - cubePivot[2]);
				cubeRot.transform(c);
				cx = c.x + cubePivot[0];
				cy = c.y + cubePivot[1];
				cz = c.z + cubePivot[2];
			}
			decoCubes.add(new DecoCubeInfo(
				decoBit,
				boneName,
				new float[] {cx, cy, cz},
				new float[] {Math.abs(size[0]), Math.abs(size[1]), Math.abs(size[2])}
			));
		}

		float x0 = origin[0] - inflate;
		float y0 = origin[1] - inflate;
		float z0 = origin[2] - inflate;
		float x1 = origin[0] + size[0] + inflate;
		float y1 = origin[1] + size[1] + inflate;
		float z1 = origin[2] + size[2] + inflate;

		JsonElement uvEl = cube.get("uv");
		if (uvEl != null && uvEl.isJsonObject()) {
			JsonObject faceMap = uvEl.getAsJsonObject();
			for (Face face : Face.values()) {
				String key = face.name().toLowerCase(java.util.Locale.ROOT);
				if (!faceMap.has(key) || faceMap.get(key).isJsonNull()) {
					continue;
				}
				JsonObject fuv = faceMap.getAsJsonObject(key);
				float[] uv = reqVec2(fuv, "uv", key + ".uv");
				float[] uvSize = fuv.has("uv_size") && !fuv.get("uv_size").isJsonNull()
					? reqVec2(fuv, "uv_size", key + ".uv_size")
					: new float[2];
				float u0 = uv[0] / texWidth;
				float v0 = uv[1] / texHeight;
				float u1 = (uv[0] + uvSize[0]) / texWidth;
				float v1 = (uv[1] + uvSize[1]) / texHeight;
				out.add(bakeFaceQuad(face, x0, y0, z0, x1, y1, z1, u0, v0, u1, v1, cubePivot, cubeRot, decoBit));
			}
			return;
		}

		float[] boxUv = (uvEl != null && uvEl.isJsonArray())
			? parseVec2(uvEl.getAsJsonArray(), "cube.uv")
			: new float[2];
		emitBoxUvCube(x0, y0, z0, x1, y1, z1, size, boxUv[0], boxUv[1], mirror, texWidth, texHeight, cubePivot, cubeRot, decoBit, out);
	}

	private static void emitBoxUvCube(
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float[] size,
		float u, float v,
		boolean mirror,
		int texW, int texH,
		float[] cubePivot,
		Quaternionf cubeRot,
		int decoBit,
		List<BakedQuad> out
	) {
		float w = size[0];
		float h = size[1];
		float d = size[2];
		for (Face face : Face.values()) {
			float fu0;
			float fv0;
			float fu1;
			float fv1;
			switch (face) {
				case EAST -> {
					float rx = mirror ? u + d + w : u;
					fu0 = rx;
					fv0 = v + d;
					fu1 = rx + d;
					fv1 = v + d + h;
				}
				case WEST -> {
					float rx = mirror ? u : u + d + w;
					fu0 = rx;
					fv0 = v + d;
					fu1 = rx + d;
					fv1 = v + d + h;
				}
				case NORTH -> {
					fu0 = u + d;
					fv0 = v + d;
					fu1 = u + d + w;
					fv1 = v + d + h;
				}
				case SOUTH -> {
					fu0 = u + d + w + d;
					fv0 = v + d;
					fu1 = u + d + w + d + w;
					fv1 = v + d + h;
				}
				case UP -> {
					// Match Blockbench Bedrock up convention: uv at South-East, uv+uv_size at North-West.
					fu0 = u + d + w;
					fv0 = v + d;
					fu1 = u + d;
					fv1 = v;
				}
				case DOWN -> {
					fu0 = u + d + w + w;
					fv0 = v + d;
					fu1 = u + d + w;
					fv1 = v;
				}
				default -> throw new IllegalStateException();
			}
			if (mirror) {
				float tmp = fu0;
				fu0 = fu1;
				fu1 = tmp;
			}
			out.add(bakeFaceQuad(
				face, x0, y0, z0, x1, y1, z1,
				fu0 / texW, fv0 / texH, fu1 / texW, fv1 / texH,
				cubePivot, cubeRot, decoBit
			));
		}
	}

	private static BakedQuad bakeFaceQuad(
		Face face,
		float x0, float y0, float z0,
		float x1, float y1, float z1,
		float u0, float v0, float u1, float v1,
		float[] pivot,
		Quaternionf rot,
		int decoBit
	) {
		// Corners in (TL, TR, BR, BL) order as viewed from outside in right-handed world space (x_world = -x_geo).
		BakedVertex tl;
		BakedVertex tr;
		BakedVertex br;
		BakedVertex bl;
		switch (face) {
			case NORTH -> {
				tl = new BakedVertex(x0, y1, z0, u0, v0);
				tr = new BakedVertex(x1, y1, z0, u1, v0);
				br = new BakedVertex(x1, y0, z0, u1, v1);
				bl = new BakedVertex(x0, y0, z0, u0, v1);
			}
			case SOUTH -> {
				tl = new BakedVertex(x1, y1, z1, u0, v0);
				tr = new BakedVertex(x0, y1, z1, u1, v0);
				br = new BakedVertex(x0, y0, z1, u1, v1);
				bl = new BakedVertex(x1, y0, z1, u0, v1);
			}
			case EAST -> {
				tl = new BakedVertex(x0, y1, z1, u0, v0);
				tr = new BakedVertex(x0, y1, z0, u1, v0);
				br = new BakedVertex(x0, y0, z0, u1, v1);
				bl = new BakedVertex(x0, y0, z1, u0, v1);
			}
			case WEST -> {
				tl = new BakedVertex(x1, y1, z0, u0, v0);
				tr = new BakedVertex(x1, y1, z1, u1, v0);
				br = new BakedVertex(x1, y0, z1, u1, v1);
				bl = new BakedVertex(x1, y0, z0, u0, v1);
			}
			case UP -> {
				// Bedrock per-face up places uv (u0,v0) at SE (-X_geo,+Z) and uv+uv_size (u1,v1) at NW (+X_geo,-Z).
				tl = new BakedVertex(x1, y1, z0, u1, v1);
				tr = new BakedVertex(x0, y1, z0, u0, v1);
				br = new BakedVertex(x0, y1, z1, u0, v0);
				bl = new BakedVertex(x1, y1, z1, u1, v0);
			}
			case DOWN -> {
				tl = new BakedVertex(x1, y0, z1, u1, v1);
				tr = new BakedVertex(x0, y0, z1, u0, v1);
				br = new BakedVertex(x0, y0, z0, u0, v0);
				bl = new BakedVertex(x1, y0, z0, u1, v0);
			}
			default -> throw new IllegalStateException();
		}

		// Reverse order (v0, v3, v2, v1) = (tl, bl, br, tr) so X-reflection produces positive CCW winding.
		BakedVertex rv0 = tl;
		BakedVertex rv1 = bl;
		BakedVertex rv2 = br;
		BakedVertex rv3 = tr;
		float nx = face.nx;
		float ny = face.ny;
		float nz = face.nz;

		if (rot != null) {
			rv0 = rotateVertex(rv0, pivot, rot);
			rv1 = rotateVertex(rv1, pivot, rot);
			rv2 = rotateVertex(rv2, pivot, rot);
			rv3 = rotateVertex(rv3, pivot, rot);
			Vector3f n = rot.transform(new Vector3f(nx, ny, nz)).normalize();
			nx = n.x;
			ny = n.y;
			nz = n.z;
		}
		return new BakedQuad(rv0, rv1, rv2, rv3, nx, ny, nz, decoBit);
	}

	private static BakedVertex rotateVertex(BakedVertex v, float[] pivot, Quaternionf rot) {
		Vector3f p = new Vector3f(v.x() - pivot[0], v.y() - pivot[1], v.z() - pivot[2]);
		rot.transform(p);
		return new BakedVertex(p.x + pivot[0], p.y + pivot[1], p.z + pivot[2], v.u(), v.v());
	}

	private static String reqStr(JsonObject obj, String key) {
		if (!obj.has(key) || obj.get(key).isJsonNull()) {
			throw new IllegalArgumentException("missing field `" + key + "`");
		}
		return obj.get(key).getAsString();
	}

	private static String optStr(JsonObject obj, String key) {
		return obj.has(key) && !obj.get(key).isJsonNull() ? obj.get(key).getAsString() : null;
	}

	private static JsonObject reqObj(JsonObject obj, String key) {
		if (!obj.has(key) || !obj.get(key).isJsonObject()) {
			throw new IllegalArgumentException("missing object `" + key + "`");
		}
		return obj.getAsJsonObject(key);
	}

	private static JsonArray reqArray(JsonObject obj, String key) {
		if (!obj.has(key) || !obj.get(key).isJsonArray()) {
			throw new IllegalArgumentException("missing array `" + key + "`");
		}
		return obj.getAsJsonArray(key);
	}

	private static float[] optVec3(JsonObject obj, String key, float[] fallback, String label) {
		return obj.has(key) && !obj.get(key).isJsonNull()
			? reqVec3(obj, key, label)
			: fallback;
	}

	private static float[] reqVec3(JsonObject obj, String key, String label) {
		JsonArray arr = reqArray(obj, key);
		if (arr.size() != 3) {
			throw new IllegalArgumentException(label + " must have length 3");
		}
		return new float[] {
			finite(arr.get(0).getAsFloat(), label),
			finite(arr.get(1).getAsFloat(), label),
			finite(arr.get(2).getAsFloat(), label)
		};
	}

	private static float[] reqVec2(JsonObject obj, String key, String label) {
		return parseVec2(reqArray(obj, key), label);
	}

	private static float[] parseVec2(JsonArray arr, String label) {
		if (arr.size() != 2) {
			throw new IllegalArgumentException(label + " must have length 2");
		}
		return new float[] {
			finite(arr.get(0).getAsFloat(), label),
			finite(arr.get(1).getAsFloat(), label)
		};
	}

	private static void checkVec(float[] vec, int len, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != len) {
			throw new IllegalArgumentException(name + " must have length " + len);
		}
		for (float v : vec) {
			finite(v, name);
		}
	}

	private static float finite(float v, String label) {
		if (!Float.isFinite(v)) {
			throw new IllegalArgumentException("non-finite float in " + label);
		}
		return v;
	}
}

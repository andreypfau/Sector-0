package com.sector0.client.model;

import java.util.Arrays;
import java.util.List;
import java.util.Objects;
import java.util.Optional;
import org.joml.Quaternionf;

/**
 * Parsed Bedrock / GeckoLib {@code .geo.json} model with pre-baked quads in model rest units ({@code 16 u = 1 m}).
 */
public record GeoModel(
	String formatVersion,
	String identifier,
	int textureWidth,
	int textureHeight,
	List<GeoBone> bones,
	List<DecoCubeInfo> decoCubes
) {
	public GeoModel(
		String formatVersion,
		String identifier,
		int textureWidth,
		int textureHeight,
		List<GeoBone> bones
	) {
		this(formatVersion, identifier, textureWidth, textureHeight, bones, List.of());
	}

	public GeoModel {
		formatVersion = Objects.requireNonNull(formatVersion, "formatVersion");
		identifier = Objects.requireNonNull(identifier, "identifier");
		if (textureWidth <= 0 || textureHeight <= 0) {
			throw new IllegalArgumentException("texture dimensions must be positive");
		}
		bones = List.copyOf(Objects.requireNonNull(bones, "bones"));
		decoCubes = decoCubes == null ? List.of() : List.copyOf(decoCubes);
	}

	public Optional<DecoCubeInfo> findDecoCube(int bit) {
		if (bit < 0 || bit >= decoCubes.size()) {
			return Optional.empty();
		}
		DecoCubeInfo info = decoCubes.get(bit);
		return info.bit() == bit ? Optional.of(info) : Optional.empty();
	}

	public record DecoCubeInfo(
		int bit,
		String parentBone,
		float[] centerGeo,
		float[] sizeGeo
	) {
		public DecoCubeInfo {
			parentBone = Objects.requireNonNull(parentBone, "parentBone");
			centerGeo = copyVec3(centerGeo, "centerGeo");
			sizeGeo = copyVec3(sizeGeo, "sizeGeo");
		}

		@Override
		public float[] centerGeo() {
			return centerGeo.clone();
		}

		@Override
		public float[] sizeGeo() {
			return sizeGeo.clone();
		}
	}

	public Optional<GeoBone> findBone(String name) {
		if (name == null) {
			return Optional.empty();
		}
		for (GeoBone bone : bones) {
			if (bone.name().equals(name)) {
				return Optional.of(bone);
			}
		}
		return Optional.empty();
	}

	public int boneIndex(String name) {
		if (name == null) {
			return -1;
		}
		for (int i = 0; i < bones.size(); i++) {
			if (bones.get(i).name().equals(name)) {
				return i;
			}
		}
		return -1;
	}

	public int totalCubes() {
		int sum = 0;
		for (GeoBone bone : bones) {
			sum += bone.cubeCount();
		}
		return sum;
	}

	public record BakedVertex(float x, float y, float z, float u, float v) {
	}

	public record BakedQuad(
		BakedVertex v0,
		BakedVertex v1,
		BakedVertex v2,
		BakedVertex v3,
		float nx,
		float ny,
		float nz,
		int decoBit
	) {
		public BakedQuad(
			BakedVertex v0,
			BakedVertex v1,
			BakedVertex v2,
			BakedVertex v3,
			float nx,
			float ny,
			float nz
		) {
			this(v0, v1, v2, v3, nx, ny, nz, -1);
		}

		public BakedQuad {
			Objects.requireNonNull(v0, "v0");
			Objects.requireNonNull(v1, "v1");
			Objects.requireNonNull(v2, "v2");
			Objects.requireNonNull(v3, "v3");
		}

		public BakedVertex[] vertices() {
			return new BakedVertex[] { v0, v1, v2, v3 };
		}

		public float[] normal() {
			return new float[] { nx, ny, nz };
		}
	}

	public record GeoBone(
		String name,
		String parent,
		float[] pivot,
		float[] rotationDeg,
		Quaternionf restRotationQuat,
		int cubeCount,
		List<BakedQuad> quads
	) {
		public GeoBone {
			name = Objects.requireNonNull(name, "name");
			pivot = copyVec3(pivot, "pivot");
			rotationDeg = copyVec3(rotationDeg, "rotationDeg");
			restRotationQuat = new Quaternionf(Objects.requireNonNull(restRotationQuat, "restRotationQuat"));
			if (cubeCount < 0) {
				throw new IllegalArgumentException("cubeCount must be >= 0");
			}
			quads = List.copyOf(Objects.requireNonNull(quads, "quads"));
		}

		@Override
		public float[] pivot() {
			return pivot.clone();
		}

		@Override
		public float[] rotationDeg() {
			return rotationDeg.clone();
		}

		@Override
		public Quaternionf restRotationQuat() {
			return new Quaternionf(restRotationQuat);
		}

		@Override
		public boolean equals(Object other) {
			return other instanceof GeoBone o
				&& cubeCount == o.cubeCount
				&& name.equals(o.name)
				&& Objects.equals(parent, o.parent)
				&& Arrays.equals(pivot, o.pivot)
				&& Arrays.equals(rotationDeg, o.rotationDeg)
				&& restRotationQuat.equals(o.restRotationQuat)
				&& quads.equals(o.quads);
		}

		@Override
		public int hashCode() {
			int h = Objects.hash(name, parent, restRotationQuat, cubeCount, quads);
			h = 31 * h + Arrays.hashCode(pivot);
			h = 31 * h + Arrays.hashCode(rotationDeg);
			return h;
		}
	}

	private static float[] copyVec3(float[] vec, String name) {
		Objects.requireNonNull(vec, name);
		if (vec.length != 3) {
			throw new IllegalArgumentException(name + " must have length 3");
		}
		return vec.clone();
	}
}

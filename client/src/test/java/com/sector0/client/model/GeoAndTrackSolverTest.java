package com.sector0.client.model;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import java.util.List;
import java.util.Map;
import net.minecraft.resources.Identifier;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class GeoAndTrackSolverTest {
	@Test
	void parsesAbramsGeoAndSpecWithExactCounts() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		assertSame(assets, registry.get("m1a2_sepv3_abrams"));

		GeoModel geo = assets.geo();
		VehicleSpec spec = assets.spec();

		assertEquals(53, geo.bones().size());
		assertTrue(geo.totalCubes() >= 475, "expected detailed Abrams model, got " + geo.totalCubes());
		assertEquals(1024, geo.textureWidth());
		assertEquals(1024, geo.textureHeight());
		assertTrue(geo.findBone("turret").isPresent());
		assertTrue(geo.findBone("barrel").isPresent());

		assertEquals("m1a2_sepv3_abrams", spec.id());
		assertEquals(16.0f, spec.unitsPerMeter(), 1e-6f);
		assertEquals(7, spec.tracksLeft().roadwheelBones().size());
		assertEquals(7, spec.tracksRight().roadwheelBones().size());
		assertEquals(3, spec.weapons().size());
		assertEquals("m256_120mm", spec.weapons().get(0).id());
		assertEquals("coax_m240", spec.weapons().get(1).id());
		assertEquals("crows_m2", spec.weapons().get(2).id());
		assertEquals(4, spec.seats().size());
		assertEquals(3, spec.optics().size());
		assertEquals(2, spec.headlights().size());
		assertEquals(2, assets.spec().smokeLaunchers().size());
		assertEquals(2, assets.spec().exhausts().size());

		assertEquals(6, assets.leftLinkQuads().size());
		assertEquals(6, assets.rightLinkQuads().size());
		assertEquals(
			Identifier.fromNamespaceAndPath("sector0", "vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.png"),
			assets.textureId()
		);

		String boxUvJson = """
			{
			  "format_version": "1.12.0",
			  "minecraft:geometry": [{
			    "description": {
			      "identifier": "geometry.box_test",
			      "texture_width": 64,
			      "texture_height": 64
			    },
			    "bones": [{
			      "name": "root",
			      "pivot": [0, 0, 0],
			      "cubes": [{
			        "origin": [-2, 0, -2],
			        "size": [4, 4, 4],
			        "inflate": 0.5,
			        "mirror": true,
			        "uv": [0, 0]
			      }]
			    }]
			  }]
			}
			""";
		GeoModel boxGeo = GeoModelLoader.parse(boxUvJson);
		assertEquals(1, boxGeo.totalCubes());
		assertEquals(6, boxGeo.bones().getFirst().quads().size());
		Matrix4f unitMirror = new Matrix4f().scaling(-1.0f / 16.0f, 1.0f / 16.0f, 1.0f / 16.0f);
		for (BakedQuad quad : boxGeo.bones().getFirst().quads()) {
			assertOutwardCcwWinding(quad, unitMirror);
		}
		assertThrows(IllegalArgumentException.class, () -> registry.get("../m1a2_sepv3_abrams"));
		assertThrows(IllegalArgumentException.class, () -> registry.get("a/b"));
	}

	@Test
	void preservesBedrockXMirrorYawSignAndOutwardCcwWinding() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		GeoModel geo = assets.geo();
		VehicleSpec spec = assets.spec();

		Map<String, Matrix4f> restBones = VehicleRigSolver.solveHullLocalBones(geo, spec, RigPose.rest());

		GeoBone citv = geo.findBone("commander_sight").orElseThrow();
		Vector3f citvPos = restBones.get("commander_sight").transformPosition(new Vector3f(citv.pivot()));
		assertTrue(citvPos.x < -0.5f, "commander_sight (CITV) should sit on left (-X_world), got " + citvPos);

		GeoBone rcws = geo.findBone("rcws_gun").orElseThrow();
		Vector3f rcwsPos = restBones.get("rcws_gun").transformPosition(new Vector3f(rcws.pivot()));
		assertTrue(rcwsPos.x > 0.5f, "rcws_gun (CROWS) should sit on right (+X_world), got " + rcwsPos);

		float[] muzzleGeo = spec.findWeapon("m256_120mm").orElseThrow().muzzlePos();
		Vector3f muzzleRest = restBones.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		assertTrue(muzzleRest.z < -5.0f, "muzzle at rest should point forward (-Z_world), got " + muzzleRest);

		RigPose yaw90 = new RigPose(
			(float) (Math.PI / 2.0), 0.0f, 0.0f, 0.0f,
			new float[7], new float[7], 0.0f, 0.0f, false
		);
		Map<String, Matrix4f> yawBones = VehicleRigSolver.solveHullLocalBones(geo, spec, yaw90);
		Vector3f muzzleYaw90 = yawBones.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		assertTrue(
			muzzleYaw90.x < -3.5f && Math.abs(muzzleYaw90.z - (-3.0f / 16.0f)) < 0.05f,
			"+PI/2 yaw should rotate barrel from -Z_world to -X_world (CCW), got " + muzzleYaw90
		);

		RigPose pitchUp = new RigPose(
			0.0f, 0.2f, 0.0f, 0.0f,
			new float[7], new float[7], 0.0f, 0.0f, false
		);
		Map<String, Matrix4f> pitchBones = VehicleRigSolver.solveHullLocalBones(geo, spec, pitchUp);
		Vector3f muzzlePitchUp = pitchBones.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		assertTrue(
			muzzlePitchUp.y > muzzleRest.y + 0.5f,
			"+0.2 rad turret pitch should raise muzzle +Y_world, rest=" + muzzleRest + " pitched=" + muzzlePitchUp
		);

		float[] rcwsMuzzleGeo = spec.findWeapon("crows_m2").orElseThrow().muzzlePos();
		Vector3f rcwsMuzzleRest = restBones.get("rcws_gun").transformPosition(new Vector3f(rcwsMuzzleGeo));
		RigPose rcwsPosed = new RigPose(
			0.0f, 0.0f, (float) (Math.PI / 2.0), 0.25f,
			new float[7], new float[7], 0.0f, 0.0f, false
		);
		Map<String, Matrix4f> rcwsBones = VehicleRigSolver.solveHullLocalBones(geo, spec, rcwsPosed);
		Vector3f rcwsMuzzlePosed = rcwsBones.get("rcws_gun").transformPosition(new Vector3f(rcwsMuzzleGeo));
		assertTrue(rcwsMuzzlePosed.x < 0.0f && rcwsMuzzlePosed.y > rcwsMuzzleRest.y + 0.15f,
			"RCWS +PI/2 yaw & +0.25 pitch should point toward -X_world and up, got " + rcwsMuzzlePosed);

		String unitCubeJson = """
			{
			  "format_version": "1.12.0",
			  "minecraft:geometry": [{
			    "description": {
			      "identifier": "geometry.unit_cube",
			      "texture_width": 64,
			      "texture_height": 64
			    },
			    "bones": [{
			      "name": "root",
			      "pivot": [0, 0, 0],
			      "cubes": [{
			        "origin": [0, 0, 0],
			        "size": [1, 1, 1],
			        "uv": {
			          "north": {"uv": [0, 0], "uv_size": [1, 1]},
			          "south": {"uv": [1, 0], "uv_size": [1, 1]},
			          "east":  {"uv": [2, 0], "uv_size": [1, 1]},
			          "west":  {"uv": [3, 0], "uv_size": [1, 1]},
			          "up":    {"uv": [5, 1], "uv_size": [-1, -1]},
			          "down":  {"uv": [6, 1], "uv_size": [-1, -1]}
			        }
			      }]
			    }]
			  }]
			}
			""";
		GeoModel unitCube = GeoModelLoader.parse(unitCubeJson);
		Matrix4f mirrorScale = new Matrix4f().scaling(-1.0f / 16.0f, 1.0f / 16.0f, 1.0f / 16.0f);
		for (BakedQuad quad : unitCube.bones().getFirst().quads()) {
			assertOutwardCcwWinding(quad, mirrorScale);
		}
		for (GeoBone bone : geo.bones()) {
			Matrix4f boneMat = restBones.get(bone.name());
			if (boneMat != null) {
				for (BakedQuad quad : bone.quads()) {
					assertOutwardCcwWinding(quad, boneMat);
				}
			}
		}
		for (BakedQuad quad : assets.leftLinkQuads()) {
			assertOutwardCcwWinding(quad, mirrorScale);
			assertTrue(quad.v0().u() >= 550.9f / 1024.0f && quad.v0().u() <= 561.1f / 1024.0f);
			assertTrue(quad.v0().v() >= 479.9f / 1024.0f && quad.v0().v() <= 482.1f / 1024.0f);
		}
	}

	@Test
	void appliesRoadwheelSuspensionOffsetsAndHidesDetachedTurret() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		GeoModel geo = assets.geo();
		VehicleSpec spec = assets.spec();

		Map<String, Matrix4f> restBones = VehicleRigSolver.solveHullLocalBones(geo, spec, RigPose.rest());
		assertFalse(restBones.containsKey("track_belt_left"));
		assertFalse(restBones.containsKey("track_belt_right"));
		assertTrue(restBones.containsKey("turret"));

		float[] leftOffsets = new float[7];
		leftOffsets[3] = 2.0f;
		RigPose bumped = new RigPose(
			0.0f, 0.0f, 0.0f, 0.0f,
			leftOffsets, new float[7], 9.8f, 0.0f, true
		);
		Map<String, Matrix4f> bumpedBones = VehicleRigSolver.solveHullLocalBones(geo, spec, bumped);

		GeoBone wheelL4 = geo.findBone("wheel_l4").orElseThrow();
		Vector3f restCenter = restBones.get("wheel_l4").transformPosition(new Vector3f(wheelL4.pivot()));
		Vector3f bumpedCenter = bumpedBones.get("wheel_l4").transformPosition(new Vector3f(wheelL4.pivot()));
		assertEquals(2.0f / 16.0f, bumpedCenter.y - restCenter.y, 1e-5f);

		// Forward track travel rolls roadwheel top toward -Z (negative rotation around +X).
		Vector3f restTop = restBones.get("wheel_l4").transformPosition(
			new Vector3f(wheelL4.pivot()[0], wheelL4.pivot()[1] + 4.9f, wheelL4.pivot()[2])
		);
		Vector3f rolledTop = bumpedBones.get("wheel_l4").transformPosition(
			new Vector3f(wheelL4.pivot()[0], wheelL4.pivot()[1] + 4.9f, wheelL4.pivot()[2])
		);
		assertTrue(rolledTop.z < restTop.z, "positive trackDist must roll wheel top forward (-Z)");

		GeoBone idlerL = geo.findBone("idler_left").orElseThrow();
		Vector3f idlerRestTop = restBones.get("idler_left").transformPosition(
			new Vector3f(idlerL.pivot()[0], idlerL.pivot()[1] + 4.2f, idlerL.pivot()[2])
		);
		Vector3f idlerRolledTop = bumpedBones.get("idler_left").transformPosition(
			new Vector3f(idlerL.pivot()[0], idlerL.pivot()[1] + 4.2f, idlerL.pivot()[2])
		);
		assertTrue(idlerRolledTop.z < idlerRestTop.z, "positive trackDist must roll idler top forward (-Z)");

		assertFalse(bumpedBones.containsKey("turret"));
		assertFalse(bumpedBones.containsKey("turret_shell"));
		assertFalse(bumpedBones.containsKey("gun_mantlet"));
		assertFalse(bumpedBones.containsKey("barrel"));
		assertFalse(bumpedBones.containsKey("rcws_gun"));
		assertTrue(bumpedBones.containsKey("hull_body"));

		Map<String, Matrix4f> detached = VehicleRigSolver.solveDetachedTurretSubtree(geo, spec);
		assertTrue(detached.containsKey("turret"));
		assertTrue(detached.containsKey("gun_mantlet"));
		assertTrue(detached.containsKey("barrel"));
		assertTrue(detached.containsKey("rcws_gun"));
		assertFalse(detached.containsKey("hull_body"));

		GeoBone turretBone = geo.findBone("turret").orElseThrow();
		Vector3f detachedOrigin = detached.get("turret").transformPosition(new Vector3f(turretBone.pivot()));
		assertEquals(0.0f, detachedOrigin.length(), 1e-5f);
	}

	@Test
	void trackSplineSolverMatchesRustClosedLoopAndBumpDeformation() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleSpec spec = registry.get("m1a2_sepv3_abrams").spec();
		var side = spec.tracksLeft();

		float[] neutral = new float[side.roadwheelCenters().size()];
		List<TrackLinkPose> rest = TrackSplineSolver.solve(side, neutral, 0.0f);
		assertTrue(rest.size() > 60, "expected full closed loop of links, got " + rest.size());

		float minY = Float.POSITIVE_INFINITY;
		float maxY = Float.NEGATIVE_INFINITY;
		for (TrackLinkPose p : rest) {
			assertTrue(Float.isFinite(p.x()) && Float.isFinite(p.y()) && Float.isFinite(p.z()) && Float.isFinite(p.pitchRad()));
			minY = Math.min(minY, p.y());
			maxY = Math.max(maxY, p.y());
		}
		assertTrue(minY >= 0.0f && minY < 2.5f, "minY=" + minY);
		assertTrue(maxY > 17.5f && maxY <= 22.0f, "maxY=" + maxY);

		float[] compressed = neutral.clone();
		compressed[3] = 3.0f;
		List<TrackLinkPose> bumped = TrackSplineSolver.solve(side, compressed, 0.0f);
		double avgRestMid = averageBottomYNearZ(rest, -0.5f);
		double avgBumpMid = averageBottomYNearZ(bumped, -0.5f);
		assertTrue(avgBumpMid > avgRestMid + 1.5, "bottom links near z=-0.5 should lift when wheel_l4 rises");

		List<TrackLinkPose> shifted = TrackSplineSolver.solve(side, neutral, 0.8f);
		assertEquals(rest.size(), shifted.size());
		int topIdx = -1;
		for (int i = 0; i < rest.size(); i++) {
			TrackLinkPose p = rest.get(i);
			if (p.y() > 17.0f && Math.abs(p.z()) < 10.0f) {
				topIdx = i;
				break;
			}
		}
		assertTrue(topIdx >= 0);
		float dzTop = shifted.get(topIdx).z() - rest.get(topIdx).z();
		assertTrue(dzTop < -0.5f && dzTop > -1.2f, "upper return link should shift forward (-Z), dzTop=" + dzTop);

		float[] badOffsets = new float[] { Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY };
		List<TrackLinkPose> sanitized = TrackSplineSolver.solve(side, badOffsets, Float.NaN);
		assertEquals(rest.size(), sanitized.size());
		for (TrackLinkPose p : sanitized) {
			assertTrue(Float.isFinite(p.x()) && Float.isFinite(p.y()) && Float.isFinite(p.z()) && Float.isFinite(p.pitchRad()));
		}

		// Drooping middle wheels over a trench/gap should drop and sag the lower track belt visibly below flat rest.
		float[] drooped = neutral.clone();
		drooped[2] = -side.suspensionTravelDown();
		drooped[3] = -side.suspensionTravelDown();
		drooped[4] = -side.suspensionTravelDown();
		List<TrackLinkPose> sagged = TrackSplineSolver.solve(side, drooped, 0.0f);
		double avgSaggedMid = averageBottomYNearZ(sagged, -7.25f);
		double avgRestMidGap = averageBottomYNearZ(rest, -7.25f);
		assertTrue(
			avgSaggedMid < avgRestMidGap - side.suspensionTravelDown() - 0.35,
			"drooped middle wheels over a gap should sag track lower than wheel chord alone: rest="
				+ avgRestMidGap + " sagged=" + avgSaggedMid
		);

		// Steep adjacent wheel height delta (+5 u compressed next to -5 u drooped) must wrap cleanly
		// around the lower wheel rim without slicing inside either wheel's tire radius.
		float[] steepStep = neutral.clone();
		steepStep[2] = 5.0f;
		steepStep[3] = -5.0f;
		List<TrackLinkPose> wrapped = TrackSplineSolver.solve(side, steepStep, 0.0f);
		float[] c2 = side.roadwheelCenters().get(2);
		float[] c3 = side.roadwheelCenters().get(3);
		float w2z = c2[2];
		float w2y = c2[1] + 5.0f;
		float w3z = c3[2];
		float w3y = c3[1] - 5.0f;
		float minTireClearance = side.roadwheelRadius() - 0.15f;
		for (TrackLinkPose link : wrapped) {
			if (link.y() < 14.0f && link.z() >= w2z && link.z() <= w3z) {
				float d2 = (float) Math.hypot(link.z() - w2z, link.y() - w2y);
				float d3 = (float) Math.hypot(link.z() - w3z, link.y() - w3y);
				assertTrue(d2 >= minTireClearance, "lower track link cut into compressed wheel 2: d=" + d2 + " link=" + link);
				assertTrue(d3 >= minTireClearance, "lower track link cut into drooped wheel 3: d=" + d3 + " link=" + link);
			}
		}

		// War Thunder-style broken track must remove the upper return run (exposing bare roadwheels)
		// and lay an open ground strip with fewer links strictly below roadwheel top height.
		List<TrackLinkPose> broken = TrackSplineSolver.solveBroken(side, neutral);
		assertTrue(broken.size() >= 25 && broken.size() < rest.size() * 0.7,
			"broken track should omit upper return run: broken=" + broken.size() + " intact=" + rest.size());
		float brokenMaxY = Float.NEGATIVE_INFINITY;
		for (TrackLinkPose link : broken) {
			assertTrue(Float.isFinite(link.x()) && Float.isFinite(link.y()) && Float.isFinite(link.z()) && Float.isFinite(link.pitchRad()));
			brokenMaxY = Math.max(brokenMaxY, link.y());
		}
		assertTrue(brokenMaxY < 6.0f, "broken track links must stay dropped on ground (no upper return), maxY=" + brokenMaxY);
	}

	private static double averageBottomYNearZ(List<TrackLinkPose> links, float targetZ) {
		double sum = 0.0;
		int count = 0;
		for (TrackLinkPose l : links) {
			if (l.y() < 10.0f && Math.abs(l.z() - targetZ) < 4.0f) {
				sum += l.y();
				count++;
			}
		}
		assertTrue(count > 0);
		return sum / count;
	}

	private static void assertOutwardCcwWinding(BakedQuad quad, Matrix4f mat) {
		Vector3f v0 = mat.transformPosition(new Vector3f(quad.v0().x(), quad.v0().y(), quad.v0().z()));
		Vector3f v1 = mat.transformPosition(new Vector3f(quad.v1().x(), quad.v1().y(), quad.v1().z()));
		Vector3f v2 = mat.transformPosition(new Vector3f(quad.v2().x(), quad.v2().y(), quad.v2().z()));
		Vector3f e1 = v1.sub(v0, new Vector3f());
		Vector3f e2 = v2.sub(v0, new Vector3f());
		Vector3f cross = e1.cross(e2, new Vector3f()).normalize();
		Vector3f normal = mat.transformDirection(new Vector3f(quad.nx(), quad.ny(), quad.nz())).normalize();
		float dot = cross.dot(normal);
		assertTrue(dot > 0.99f, "expected CCW outward winding after X-reflection, dot=" + dot);
	}
}

package com.sector0.client.model;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import com.sector0.client.input.VehicleCollisionHelper;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.VehicleSpec.CabRadioDef;
import com.sector0.client.model.VehicleSpec.CabRadioStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.radio.EquipmentAssetRegistry;
import com.sector0.client.radio.EquipmentAssetRegistry.EquipmentAssets;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.GeoModel.GeoBone;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.VehicleClientEntity;
import java.awt.image.BufferedImage;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.Set;
import javax.imageio.ImageIO;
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

	@Test
	void solvesArtilleryDeployAnimationsHimarsNoDoubleRotateCraneAndWheeledSteeringSpin() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();

		// 1. Msta-S: rear spade rotates downward and rearward when deployed.
		VehicleAssets msta = registry.get("msta_s_2s19m2");
		GeoBone spade = msta.geo().findBone("spade_rear").orElseThrow();
		Map<String, Matrix4f> mstaRest = VehicleRigSolver.solveHullLocalBones(
			msta.geo(), msta.spec(), RigPose.rest(), 0.0f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> mstaDeployed = VehicleRigSolver.solveHullLocalBones(
			msta.geo(), msta.spec(), RigPose.rest(), 1.0f, 0.0f, 0.0f
		);
		Vector3f spadeTopGeo = new Vector3f(0.0f, 21.8f, 59.5f);
		Vector3f spadeTopRest = mstaRest.get("spade_rear").transformPosition(new Vector3f(spadeTopGeo));
		Vector3f spadeTopDep = mstaDeployed.get("spade_rear").transformPosition(new Vector3f(spadeTopGeo));
		float spadePivotY = spade.pivot()[1] / 16.0f;
		assertTrue(spadeTopRest.y > spadePivotY + 0.5f, "stowed spade top should sit above pivot");
		assertTrue(spadeTopDep.y < spadePivotY - 0.25f, "deployed spade must rotate downward, got " + spadeTopDep);
		assertTrue(spadeTopDep.z > spadeTopRest.z + 0.2f, "deployed spade must swing rearward, got " + spadeTopDep);
		for (BakedQuad q : spade.quads()) {
			assertOutwardCcwWinding(q, mstaDeployed.get("spade_rear"));
		}

		// 2. BM-21 Grad: outriggers lower -8.5u, cab shields fold down, front wheels steer + spin + suspend.
		VehicleAssets grad = registry.get("bm21_grad");
		assertTrue(grad.spec().findSeat("driver_main").orElseThrow().isEnclosed(), "bm21_grad driver_main must default enclosed");
		assertFalse(grad.spec().findSeat("gunner_override").orElseThrow().isEnclosed(), "bm21_grad gunner_override must be exposed");
		Map<String, Matrix4f> gradRest = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 0.0f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> gradEarly = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 0.10f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> gradMid = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 0.425f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> gradDeployed = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 1.0f, 0.0f, 0.0f
		);

		for (String outriggerName : List.of("outrigger_left", "outrigger_right")) {
			GeoBone ob = grad.geo().findBone(outriggerName).orElseThrow();
			Vector3f pRest = gradRest.get(outriggerName).transformPosition(new Vector3f(ob.pivot()));
			Vector3f pMid = gradMid.get(outriggerName).transformPosition(new Vector3f(ob.pivot()));
			Vector3f pDep = gradDeployed.get(outriggerName).transformPosition(new Vector3f(ob.pivot()));
			assertEquals(-4.25f / 16.0f, pMid.y - pRest.y, 1e-4f, outriggerName + " midpoint offset");
			assertEquals(-8.5f / 16.0f, pDep.y - pRest.y, 1e-4f, outriggerName + " deployed offset");
		}

		for (String shieldName : List.of("cab_shield_left", "cab_shield_right")) {
			GeoBone sb = grad.geo().findBone(shieldName).orElseThrow();
			Vector3f edgeGeo = new Vector3f(sb.pivot()[0], 43.85f, -22.6f);
			Vector3f eRest = gradRest.get(shieldName).transformPosition(new Vector3f(edgeGeo));
			Vector3f eEarly = gradEarly.get(shieldName).transformPosition(new Vector3f(edgeGeo));
			Vector3f eDep = gradDeployed.get(shieldName).transformPosition(new Vector3f(edgeGeo));
			assertEquals(eRest.y, eEarly.y, 1e-5f, shieldName + " must stay stowed before phaseStart 0.15");
			assertTrue(eDep.y < sb.pivot()[1] / 16.0f - 0.15f, shieldName + " must fold downward, got " + eDep);
		}

		// Grad wheeled 6x6 steering, spin, and axle suspension.
		RigPose gradDrivePose = new RigPose(
			0.0f, 0.0f, 0.0f, 0.0f,
			new float[] {2.0f, -1.0f, 1.5f},
			new float[] {-0.5f, 2.5f, 0.0f},
			8.8f, 4.4f, false
		);
		Map<String, Matrix4f> gradSteerRight = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), gradDrivePose, 0.0f, 0.5f, 0.0f
		);
		Map<String, Matrix4f> gradSteerLeft = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 0.0f, -0.5f, 0.0f
		);
		Map<String, Matrix4f> gradSpinOnly = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), gradDrivePose, 0.0f, 0.0f, 0.0f
		);

		// Suspension offsets per axle.
		GeoBone wFl = grad.geo().findBone("wheel_fl").orElseThrow();
		GeoBone wMl = grad.geo().findBone("wheel_ml").orElseThrow();
		GeoBone wRl = grad.geo().findBone("wheel_rl").orElseThrow();
		GeoBone wFr = grad.geo().findBone("wheel_fr").orElseThrow();
		GeoBone wMr = grad.geo().findBone("wheel_mr").orElseThrow();
		assertEquals(2.0f / 16.0f,
			gradSteerRight.get("wheel_fl").transformPosition(new Vector3f(wFl.pivot())).y
				- gradRest.get("wheel_fl").transformPosition(new Vector3f(wFl.pivot())).y, 1e-5f);
		assertEquals(-1.0f / 16.0f,
			gradSteerRight.get("wheel_ml").transformPosition(new Vector3f(wMl.pivot())).y
				- gradRest.get("wheel_ml").transformPosition(new Vector3f(wMl.pivot())).y, 1e-5f);
		assertEquals(1.5f / 16.0f,
			gradSteerRight.get("wheel_rl").transformPosition(new Vector3f(wRl.pivot())).y
				- gradRest.get("wheel_rl").transformPosition(new Vector3f(wRl.pivot())).y, 1e-5f);
		assertEquals(-0.5f / 16.0f,
			gradSteerRight.get("wheel_fr").transformPosition(new Vector3f(wFr.pivot())).y
				- gradRest.get("wheel_fr").transformPosition(new Vector3f(wFr.pivot())).y, 1e-5f);
		assertEquals(2.5f / 16.0f,
			gradSteerRight.get("wheel_mr").transformPosition(new Vector3f(wMr.pivot())).y
				- gradRest.get("wheel_mr").transformPosition(new Vector3f(wMr.pivot())).y, 1e-5f);

		// Steering sign: +steerAngleRad turns front (-Z) edge of front wheels toward +X_hull (right);
		// -steerAngleRad turns toward -X_hull (left); rear wheels never yaw.
		Map<String, Matrix4f> gradSteerRightNoSpin = VehicleRigSolver.solveHullLocalBones(
			grad.geo(), grad.spec(), RigPose.rest(), 0.0f, 0.5f, 0.0f
		);
		for (GeoBone frontWheel : List.of(wFl, wFr)) {
			Vector3f fwdGeo = new Vector3f(frontWheel.pivot()[0], frontWheel.pivot()[1], frontWheel.pivot()[2] - 8.8f);
			Vector3f pRest = gradRest.get(frontWheel.name()).transformPosition(new Vector3f(fwdGeo));
			Vector3f pRight = gradSteerRightNoSpin.get(frontWheel.name()).transformPosition(new Vector3f(fwdGeo));
			Vector3f pLeft = gradSteerLeft.get(frontWheel.name()).transformPosition(new Vector3f(fwdGeo));
			assertTrue(pRight.x > pRest.x + 0.2f, frontWheel.name() + " +steer must turn front toward +X_hull (right)");
			assertTrue(pLeft.x < pRest.x - 0.2f, frontWheel.name() + " -steer must turn front toward -X_hull (left)");
		}
		Vector3f rearFwdGeo = new Vector3f(wRl.pivot()[0], wRl.pivot()[1], wRl.pivot()[2] - 8.8f);
		assertEquals(
			gradRest.get("wheel_rl").transformPosition(new Vector3f(rearFwdGeo)).x,
			gradSteerRightNoSpin.get("wheel_rl").transformPosition(new Vector3f(rearFwdGeo)).x,
			1e-5f,
			"non-steerable rear wheel must not yaw"
		);

		// Spin: leftTrackDist = 8.8u (radius = 8.8u => 1.0 rad) rolls wheel top forward (-Z_hull).
		Vector3f flTopGeo = new Vector3f(wFl.pivot()[0], wFl.pivot()[1] + 8.8f, wFl.pivot()[2]);
		Vector3f flTopRest = gradRest.get("wheel_fl").transformPosition(new Vector3f(flTopGeo));
		Vector3f flTopSpun = gradSpinOnly.get("wheel_fl").transformPosition(new Vector3f(flTopGeo));
		assertEquals(-(8.8f / 16.0f) * (float) Math.sin(1.0), flTopSpun.z - flTopRest.z, 1e-4f);

		// Combined steer + spin keeps wheel axle strictly horizontal (no camber wobble).
		Vector3f axleDir = gradSteerRight.get("wheel_fl").transformDirection(new Vector3f(1.0f, 0.0f, 0.0f)).normalize();
		assertEquals(0.0f, axleDir.y, 1e-5f, "steered + spun front wheel axle must stay horizontal");

		// 3. M142 HIMARS: outriggers lower -9.0u, launcher_boom does NOT double-rotate, reload crane animates.
		VehicleAssets himars = registry.get("m142_himars");
		RigPose himarsElevated = new RigPose(
			0.0f, 0.35f, 0.0f, 0.0f, new float[3], new float[3], 0.0f, 0.0f, false
		);
		Map<String, Matrix4f> himarsRest = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), himarsElevated, 0.0f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> himarsDeployed = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), himarsElevated, 1.0f, 0.0f, 0.0f
		);
		for (String outriggerName : List.of("outrigger_left", "outrigger_right")) {
			GeoBone ob = himars.geo().findBone(outriggerName).orElseThrow();
			Vector3f pRest = himarsRest.get(outriggerName).transformPosition(new Vector3f(ob.pivot()));
			Vector3f pDep = himarsDeployed.get(outriggerName).transformPosition(new Vector3f(ob.pivot()));
			assertEquals(-9.0f / 16.0f, pDep.y - pRest.y, 1e-4f, "HIMARS " + outriggerName + " deployed offset");
		}
		// HIMARS launcher_boom ruling: pitchBone must NOT double-rotate when deployProgress == 1.0!
		assertTrue(
			himarsRest.get("launcher_boom").equals(himarsDeployed.get("launcher_boom"), 1e-5f),
			"HIMARS launcher_boom must not double-rotate from deploy anim when deployProgress == 1.0"
		);
		assertTrue(
			himarsRest.get("rocket_pod_6").equals(himarsDeployed.get("rocket_pod_6"), 1e-5f),
			"HIMARS rocket_pod_6 must follow turretPitchRad as single source of truth"
		);

		// HIMARS reload crane boom swing + pod lift at podReloadProgress = 0.5, returning to rest at 1.0.
		Map<String, Matrix4f> himarsCraneRest = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), RigPose.rest(), 1.0f, 0.0f, 0.0f
		);
		Map<String, Matrix4f> himarsCraneMid = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), RigPose.rest(), 1.0f, 0.0f, 0.5f
		);
		Map<String, Matrix4f> himarsCraneDone = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), RigPose.rest(), 1.0f, 0.0f, 1.0f
		);
		GeoBone craneBone = himars.geo().findBone("reload_crane").orElseThrow();
		GeoBone podBone = himars.geo().findBone("rocket_pod_6").orElseThrow();
		assertEquals("launcher_boom", craneBone.parent(), "HIMARS reload_crane must be parented to launcher_boom");
		assertTrue(himars.spec().findSeat("driver_main").orElseThrow().isEnclosed(), "m142_himars driver_main must default enclosed");
		// Verify reload_crane elevates integrally with launcher_boom when turretPitchRad > 0.
		Vector3f craneFrontGeo = new Vector3f(0.0f, craneBone.pivot()[1], 5.0f);
		Vector3f craneFrontFlat = himarsCraneRest.get("reload_crane").transformPosition(new Vector3f(craneFrontGeo));
		Vector3f craneFrontElevated = himarsDeployed.get("reload_crane").transformPosition(new Vector3f(craneFrontGeo));
		assertTrue(
			craneFrontElevated.y > craneFrontFlat.y + 0.5f,
			"reload_crane must elevate integrally with launcher_boom, flat=" + craneFrontFlat + " elevated=" + craneFrontElevated
		);
		Vector3f craneEndGeo = new Vector3f(0.0f, craneBone.pivot()[1], 2.2f);
		Vector3f craneEndRest = himarsCraneRest.get("reload_crane").transformPosition(new Vector3f(craneEndGeo));
		Vector3f craneEndMid = himarsCraneMid.get("reload_crane").transformPosition(new Vector3f(craneEndGeo));
		assertTrue(craneEndMid.distance(craneEndRest) > 0.15f, "reload_crane should swing during POD_SWAP mid-reload");
		Vector3f podRest = himarsCraneRest.get("rocket_pod_6").transformPosition(new Vector3f(podBone.pivot()));
		Vector3f podMid = himarsCraneMid.get("rocket_pod_6").transformPosition(new Vector3f(podBone.pivot()));
		assertTrue(podMid.y > podRest.y + 0.15f, "rocket_pod_6 should lift vertically during POD_SWAP mid-reload");
		assertTrue(
			himarsCraneRest.get("reload_crane").equals(himarsCraneDone.get("reload_crane"), 1e-5f),
			"reload_crane must return to rest at podReloadProgress == 1.0"
		);
		assertTrue(
			himarsCraneRest.get("rocket_pod_6").equals(himarsCraneDone.get("rocket_pod_6"), 1e-5f),
			"rocket_pod_6 must return to rest at podReloadProgress == 1.0"
		);

		// Non-finite inputs must stay finite.
		Map<String, Matrix4f> sanitized = VehicleRigSolver.solveHullLocalBones(
			himars.geo(), himars.spec(), RigPose.rest(), Float.NaN, Float.POSITIVE_INFINITY, Float.NEGATIVE_INFINITY
		);
		for (Matrix4f m : sanitized.values()) {
			assertTrue(m.isFinite(), "rig bone matrix must remain finite on non-finite inputs");
		}

		// 4. End-to-end Sector0WorldRenderer.interpolatePoseNs wiring for deploy, steer, and crane reload.
		long t0Ms = 10_000L;
		long t0Ns = t0Ms * 1_000_000L;
		VehicleClientEntity himarsEntity = new VehicleClientEntity(
			new VehicleSpawn(30, "m142_himars", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			t0Ms, t0Ns
		);
		VehicleState himarsLiveState = new VehicleState(
			30, 10, new double[] {0.0, 64.0, 0.0}, new float[3],
			0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[3], new float[3], 0f, 0f, 0f, 0f,
			new float[0], Optional.empty(), 1.0f, Optional.empty(),
			0, 0, 6, 0, 0, 0, 0x07, List.of(), 0,
			new int[] {6}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
			0, 1.0f, 0.4f, 0.5f, 0, 0
		);
		himarsEntity.applyState(himarsLiveState, t0Ms + 50L, t0Ns + 50_000_000L);
		InterpolatedVehiclePose livePose = Sector0WorldRenderer.interpolatePoseNs(
			himarsEntity, himars, t0Ns + 500_000_000L
		);
		GeoBone hOutL = himars.geo().findBone("outrigger_left").orElseThrow();
		GeoBone hWheelFl = himars.geo().findBone("wheel_fl").orElseThrow();
		float outRestY = himarsRest.get("outrigger_left").transformPosition(new Vector3f(hOutL.pivot())).y;
		float outLiveY = livePose.hullBones().get("outrigger_left").transformPosition(new Vector3f(hOutL.pivot())).y;
		assertEquals(-9.0f / 16.0f, outLiveY - outRestY, 1e-4f, "renderer must pass deployProgress into rig solver");
		Vector3f flFwd = new Vector3f(hWheelFl.pivot()[0], hWheelFl.pivot()[1], hWheelFl.pivot()[2] - 9.2f);
		float flRestX = himarsRest.get("wheel_fl").transformPosition(new Vector3f(flFwd)).x;
		float flLiveX = livePose.hullBones().get("wheel_fl").transformPosition(new Vector3f(flFwd)).x;
		assertTrue(flLiveX > flRestX + 0.15f, "renderer must pass steerAngleRad into rig solver");
		float podTrickleY = livePose.hullBones().get("rocket_pod_6").transformPosition(new Vector3f(podBone.pivot())).y;
		assertEquals(podRest.y, podTrickleY, 1e-4f,
			"passive trickle reload (without EXT_FLAG_POD_RELOADING) must not lift HIMARS pod");

		VehicleState himarsPodReloadState = new VehicleState(
			30, 11, new double[] {0.0, 64.0, 0.0}, new float[3],
			0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[3], new float[3], 0f, 0f, 0f, 0f,
			new float[0], Optional.empty(), 1.0f, Optional.empty(),
			0, 0, 6, 0, 0, 0, 0x07, List.of(), 0,
			new int[] {6}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(), 0L,
			Sector0Flags.EXT_FLAG_POD_RELOADING, 1.0f, 0.4f, 0.5f, 0, 0
		);
		himarsEntity.applyState(himarsPodReloadState, t0Ms + 100L, t0Ns + 100_000_000L);
		InterpolatedVehiclePose reloadingPose = Sector0WorldRenderer.interpolatePoseNs(
			himarsEntity, himars, t0Ns + 600_000_000L
		);
		float podLiveY = reloadingPose.hullBones().get("rocket_pod_6").transformPosition(new Vector3f(podBone.pivot())).y;
		assertTrue(podLiveY > podRest.y + 0.15f, "renderer must pass podReloadProgress into rig solver when EXT_FLAG_POD_RELOADING is set");
	}

	@Test
	void rotatesSteeringWheelAroundTiltedLocalZWithoutWobbleAndSwingsCabDoorsOutward() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		for (String specId : List.of("bm21_grad", "m142_himars")) {
			VehicleAssets va = registry.get(specId);
			GeoModel geo = va.geo();
			VehicleSpec spec = va.spec();
			GeoBone wheelBone = geo.findBone("steering_wheel").orElseThrow();
			GeoBone doorLeft = geo.findBone("door_left").orElseThrow();
			GeoBone doorRight = geo.findBone("door_right").orElseThrow();

			float maxSteerRad = (float) Math.toRadians(spec.wheeled().maxSteerDeg());
			assertEquals((float) Math.toRadians(185.0f), VehicleRigSolver.computeSteeringWheelSpinZRad(spec, maxSteerRad), 1e-4f);
			assertEquals((float) Math.toRadians(-185.0f), VehicleRigSolver.computeSteeringWheelSpinZRad(spec, -maxSteerRad), 1e-4f);

			Map<String, Matrix4f> rest = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, 0.0f, 0.0f, 0.0f, 0.0f
			);
			// Small positive steer (+15 deg wheel spin, pre-regrip): top of rim moves CW toward +X_hull (right).
			float smallSteerRad = maxSteerRad * (15.0f / 185.0f);
			Map<String, Matrix4f> steerRight15 = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, smallSteerRad, 0.0f, 0.0f, 0.0f
			);
			float quarterSteerRad = maxSteerRad * (45.0f / 185.0f);
			Map<String, Matrix4f> steerRight45 = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, quarterSteerRad, 0.0f, 0.0f, 0.0f
			);
			Map<String, Matrix4f> steerRightFull = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, maxSteerRad, 0.0f, 0.0f, 0.0f
			);

			float[] wp = wheelBone.pivot();
			Vector3f pivotHull = rest.get("steering_wheel").transformPosition(new Vector3f(wp));
			Vector3f wheelAxisHull = rest.get("steering_wheel")
				.transformDirection(new Vector3f(0.0f, 0.0f, 1.0f))
				.normalize();

			// Top rim point at (pivot.x, pivot.y + 3.4, pivot.z + 0.4)
			Vector3f topRimGeo = new Vector3f(wp[0], wp[1] + 3.4f, wp[2] + 0.4f);
			Vector3f topRest = rest.get("steering_wheel").transformPosition(new Vector3f(topRimGeo));
			Vector3f top45 = steerRight45.get("steering_wheel").transformPosition(new Vector3f(topRimGeo));
			Vector3f topFull = steerRightFull.get("steering_wheel").transformPosition(new Vector3f(topRimGeo));

			assertTrue(top45.x > topRest.x + 0.10f,
				specId + ": +steer (right turn) must rotate top of steering wheel CW toward +X_hull, rest=" + topRest + " rot45=" + top45);

			// Zero wobble check: axial projection onto the 34-deg tilted steering column axis stays invariant across all angles!
			float planeRest = topRest.sub(pivotHull, new Vector3f()).dot(wheelAxisHull);
			float plane45 = top45.sub(pivotHull, new Vector3f()).dot(wheelAxisHull);
			float planeFull = topFull.sub(pivotHull, new Vector3f()).dot(wheelAxisHull);
			assertEquals(planeRest, plane45, 1e-5f, specId + ": tilted steering wheel must not wobble at 45 deg");
			assertEquals(planeRest, planeFull, 1e-5f, specId + ": tilted steering wheel must not wobble at full lock 185 deg");

			// Outward CCW winding preserved on steering wheel quads at full lock.
			for (BakedQuad q : wheelBone.quads()) {
				assertOutwardCcwWinding(q, steerRightFull.get("steering_wheel"));
			}

			// Cab doors: door_left swings outward (-X_hull), door_right swings outward (+X_hull) linearly up to 75 deg.
			Map<String, Matrix4f> doorsHalf = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, 0.0f, 0.0f, 0.5f, 0.5f
			);
			Map<String, Matrix4f> doorsOpen = VehicleRigSolver.solveHullLocalBones(
				geo, spec, RigPose.rest(), 0.0f, 0.0f, 0.0f, 1.0f, 1.0f
			);
			float[] dlp = doorLeft.pivot();
			float[] drp = doorRight.pivot();
			Vector3f leftRearGeo = new Vector3f(dlp[0], dlp[1], dlp[2] + 15.0f);
			Vector3f rightRearGeo = new Vector3f(drp[0], drp[1], drp[2] + 15.0f);

			Vector3f leftRest = rest.get("door_left").transformPosition(new Vector3f(leftRearGeo));
			Vector3f leftHalf = doorsHalf.get("door_left").transformPosition(new Vector3f(leftRearGeo));
			Vector3f leftOpen = doorsOpen.get("door_left").transformPosition(new Vector3f(leftRearGeo));
			Vector3f rightRest = rest.get("door_right").transformPosition(new Vector3f(rightRearGeo));
			Vector3f rightOpen = doorsOpen.get("door_right").transformPosition(new Vector3f(rightRearGeo));

			assertTrue(leftOpen.x < leftRest.x - 0.85f,
				specId + ": door_left (+75 deg) must swing outward (-X_hull), rest=" + leftRest + " open=" + leftOpen);
			assertTrue(rightOpen.x > rightRest.x + 0.85f,
				specId + ": door_right (-75 deg) must swing outward (+X_hull), rest=" + rightRest + " open=" + rightOpen);
			// Linear door mapping (no smoothstep): progress=0.5 corresponds strictly to 37.5 deg.
			float expectedHalfDx = -(15.0f / 16.0f) * (float) Math.sin(Math.toRadians(37.5));
			assertEquals(expectedHalfDx, leftHalf.x - leftRest.x, 1e-4f,
				specId + ": door angle must map linearly without smoothstep");
			for (BakedQuad q : doorLeft.quads()) {
				assertOutwardCcwWinding(q, doorsOpen.get("door_left"));
			}
			for (BakedQuad q : doorRight.quads()) {
				assertOutwardCcwWinding(q, doorsOpen.get("door_right"));
			}

			// Hand-over-hand steering regrip across full +/-185 deg lock + 2-bone elbow reach + strict cab wall containment.
			var driverSeat = spec.findSeat("driver_main").orElseThrow();
			var poseRest = Sector0WorldRenderer.computeDriverCabPose(geo, spec, rest, driverSeat, 0.0f);
			var poseSmall = Sector0WorldRenderer.computeDriverCabPose(geo, spec, steerRight15, driverSeat, (float) Math.toRadians(15.0));
			float maxReachM = Sector0WorldRenderer.DRIVER_ARM_UPPER_LEN_M + Sector0WorldRenderer.DRIVER_ARM_FORE_LEN_M;
			float invU = 1.0f / spec.unitsPerMeter();
			float armW = Sector0WorldRenderer.MAX_CAB_ARM_WIDTH_U * invU;
			float armD = Sector0WorldRenderer.MAX_CAB_ARM_DEPTH_U * invU;
			float[] safeArmHullX = Sector0WorldRenderer.computeCabSafeArmCenterlineBoundsHullX(
				geo, spec, armW, armD, Sector0WorldRenderer.CAB_FOREARM_TIP_EXT_M
			);
			float cabOuterHalfWidthM = ("bm21_grad".equals(specId) ? 15.6f : 17.4f) * invU;

			// Gentle turns up to +/-40 deg keep both hands calmly planted without regripping.
			assertFalse(Sector0WorldRenderer.evaluateHandOverHandTarget(40.0f, true).regripping());
			assertFalse(Sector0WorldRenderer.evaluateHandOverHandTarget(40.0f, false).regripping());
			// Visual steering wheel smoother caps slew rate to <= 165 deg/s.
			float step100ms = Sector0WorldRenderer.stepVisualSteeringWheelDeg(0.0f, 185.0f, 0.10f);
			assertTrue(step100ms > 10.0f && step100ms <= 16.51f, "visual steering step must cap at 165 deg/s, got " + step100ms);

			// Symmetric 9-and-3 wide grip at steer == 0.
			assertEquals(poseRest.leftGripHullM().y, poseRest.rightGripHullM().y, 1e-4f,
				specId + ": hands must rest symmetrically at 9-and-3 when straight ahead");
			assertTrue(poseSmall.leftGripHullM().y > poseRest.leftGripHullM().y + 0.025f,
				specId + ": clockwise right steer must lift driver's left hand grip upward");
			assertTrue(poseSmall.rightGripHullM().y < poseRest.rightGripHullM().y - 0.025f,
				specId + ": clockwise right steer must pull driver's right hand grip downward");

			boolean sawLeftRegrip = false;
			boolean sawRightRegrip = false;
			for (int deg = -185; deg <= 185; deg += 5) {
				var lHand = Sector0WorldRenderer.evaluateHandOverHandTarget(deg, true);
				var rHand = Sector0WorldRenderer.evaluateHandOverHandTarget(deg, false);
				assertFalse(lHand.regripping() && rHand.regripping(),
					specId + ": at least one hand must grip the wheel at all times, deg=" + deg);
				if (lHand.regripping() && lHand.zLiftU() > 0.5f) sawLeftRegrip = true;
				if (rHand.regripping() && rHand.zLiftU() > 0.5f) sawRightRegrip = true;

				var p = Sector0WorldRenderer.computeDriverCabPose(geo, spec, rest, driverSeat, (float) Math.toRadians(deg));
				if (!lHand.regripping() && !rHand.regripping()) {
					float angSepDeg = Math.abs(rHand.clockAngleDeg() - lHand.clockAngleDeg());
					if (angSepDeg > 180.0f) {
						angSepDeg = 360.0f - angSepDeg;
					}
					assertTrue(angSepDeg >= 53.9f,
						specId + ": hands gripping simultaneously must stay >= 53.9 deg apart at deg=" + deg + ", sep=" + angSepDeg);
					float gripChordM = p.leftGripHullM().distance(p.rightGripHullM());
					assertTrue(gripChordM >= 0.18f,
						specId + ": gripping hand 3D chord must be >= 0.18 m at deg=" + deg + ", chord=" + gripChordM);
				}
				float leftDist = p.leftShoulderHullM().distance(p.leftGripHullM());
				float rightDist = p.rightShoulderHullM().distance(p.rightGripHullM());
				assertTrue(leftDist <= maxReachM,
					specId + ": left hand must stay within 2-bone arm reach at deg=" + deg + ", dist=" + leftDist);
				assertTrue(rightDist <= maxReachM,
					specId + ": right hand must stay within 2-bone arm reach at deg=" + deg + ", dist=" + rightDist);

				// Verify ALL 8 corners of BOTH driver upper-arm & forearm cuboids stay strictly inside closed cab doors!
				assertArmCuboidsInsideCabX(
					specId + "/driver_main@" + deg, p, safeArmHullX, armW, armD, cabOuterHalfWidthM
				);
			}
			assertTrue(sawLeftRegrip && sawRightRegrip,
				specId + ": full +/-185 deg sweep must exercise lifted hand-over-hand regrip for both hands");

			// 2-bone IK elbow solver bends tucked downward/outward with exact segment lengths.
			Vector3f leftElbow = Sector0WorldRenderer.solveTwoBoneElbow(
				poseRest.leftShoulderHullM(), poseRest.leftGripHullM(),
				Sector0WorldRenderer.defaultCabElbowPole(true),
				Sector0WorldRenderer.DRIVER_ARM_UPPER_LEN_M, Sector0WorldRenderer.DRIVER_ARM_FORE_LEN_M
			);
			assertEquals(Sector0WorldRenderer.DRIVER_ARM_UPPER_LEN_M,
				poseRest.leftShoulderHullM().distance(leftElbow), 1e-4f, "upper arm length must match exact IK");
			assertEquals(Sector0WorldRenderer.DRIVER_ARM_FORE_LEN_M,
				leftElbow.distance(poseRest.leftGripHullM()), 1e-4f, "forearm length must match exact IK");
			assertTrue(leftElbow.x < poseRest.leftShoulderHullM().x && leftElbow.y < poseRest.leftShoulderHullM().y,
				specId + ": left elbow must bend outward (-X) and downward (-Y), elbow=" + leftElbow);

			// 1P cab torso top sits well below eye_pos (clear of 0.05 m near plane) and legs bend toward pedals.
			Vector3f eyeHull = rest.get("cab").transformPosition(new Vector3f(driverSeat.eyePos()));
			float torsoTopY = poseRest.torsoCenterHullM().y + (4.0f / 16.0f);
			float headBotY = poseRest.headCenterHullM().y - (2.72f / 16.0f);
			assertTrue(eyeHull.y - torsoTopY >= 0.20f,
				specId + ": 1P torso must clear eye near plane (>= 0.20 m below eye), gap=" + (eyeHull.y - torsoTopY));
			assertTrue(headBotY > torsoTopY + 0.04f,
				specId + ": seated head bottom must perch cleanly on neck above torso top (headBot="
					+ headBotY + ", torsoTop=" + torsoTopY + ")");
			assertTrue(Math.abs(poseRest.headCenterHullM().z - poseRest.torsoCenterHullM().z) <= 0.025f,
				specId + ": seated head must align vertically over torso spine (headZ="
					+ poseRest.headCenterHullM().z + ", torsoZ=" + poseRest.torsoCenterHullM().z + ")");
			assertTrue(poseRest.leftFootHullM().z < poseRest.leftHipHullM().z - 0.25f,
				specId + ": seated driver legs must bend forward toward pedals");
			assertTrue(poseRest.rightFootHullM().z < poseRest.rightHipHullM().z - 0.25f,
				specId + ": seated driver right leg must bend forward toward pedals");

			// Non-driver cab passengers (commander_sight; plus HIMARS center gunner_override) stay strictly inside cab walls.
			for (var seatDef : spec.seats()) {
				if (!"cab".equals(seatDef.parentBone()) || "driver_main".equals(seatDef.id())) {
					continue;
				}
				var occPose = Sector0WorldRenderer.computeDriverCabPose(geo, spec, rest, seatDef, 0.0f);
				assertTrue(occPose != null, specId + "/" + seatDef.id() + " must produce a valid cab occupant pose");
				assertTrue(occPose.leftShoulderHullM().distance(occPose.leftGripHullM()) <= maxReachM,
					specId + "/" + seatDef.id() + " passenger left arm must stay within 2-bone reach");
				assertTrue(occPose.rightShoulderHullM().distance(occPose.rightGripHullM()) <= maxReachM,
					specId + "/" + seatDef.id() + " passenger right arm must stay within 2-bone reach");
				assertTrue(occPose.torsoCenterHullM().isFinite() && occPose.headCenterHullM().isFinite());
				assertArmCuboidsInsideCabX(
					specId + "/" + seatDef.id(), occPose, safeArmHullX, armW, armD, cabOuterHalfWidthM
				);
			}

			// End-to-end Sector0WorldRenderer.interpolatePoseNs passes live hinge-physics door progress to rig solver.
			VehicleClientEntity ent = new VehicleClientEntity(
				new VehicleSpawn(90, specId, new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
				1000L, 1_000_000_000L
			);
			ent.setCabDoorOpen(true, true);
			ent.stepDoorAnimations(0.35f, 1350L);
			InterpolatedVehiclePose poseWithDoor = Sector0WorldRenderer.interpolatePoseNs(ent, va, 2_000_000_000L);
			Vector3f liveLeftOpen = poseWithDoor.hullBones().get("door_left").transformPosition(new Vector3f(leftRearGeo));
			assertTrue(liveLeftOpen.x < leftRest.x - 0.70f,
				specId + ": renderer must pass live leftDoorProgress to rig solver, rest=" + leftRest + " live=" + liveLeftOpen);
		}
	}

	@Test
	void cabDoorHingePendulumRespondsToForwardAccelBrakingAndPlayerBump() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets gradAssets = registry.get("bm21_grad");

		// 1. Forward acceleration (-Z hull) pulls an open door shut and latches it with a slam clank!
		VehicleClientEntity veh = new VehicleClientEntity(
			new VehicleSpawn(91, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			1000L, 1_000_000_000L
		);
		veh.setCabDoorOpen(true, true);
		for (int i = 1; i <= 15; i++) {
			veh.stepDoorAnimations(0.05f, 1000L + i * 50L);
		}
		assertTrue(veh.leftDoorProgress() > 0.65f, "open door should settle wide open, got " + veh.leftDoorProgress());
		assertFalse(veh.isCabDoorLatched(true));

		long tMs = 2000L;
		double zPos = 0.0;
		float vz = 0.0f;
		for (int tick = 1; tick <= 35 && !veh.isCabDoorLatched(true); tick++) {
			vz -= 0.45f; // -9.0 m/s^2 forward (-Z) acceleration
			zPos += vz * 0.05;
			tMs += 50L;
			veh.applyState(vehicleStateVel(91, tick, zPos, 0.0f, 0.0f, vz), tMs, tMs * 1_000_000L);
			veh.stepDoorAnimations(0.05f, tMs);
		}
		assertTrue(veh.isCabDoorLatched(true), "forward acceleration must slam open door shut and latch it, prog=" + veh.leftDoorProgress());
		assertEquals(0.0f, veh.leftDoorProgress(), 1e-5f);
		assertTrue(veh.consumePendingDoorSlamSound(), "auto-slam latch must trigger pendingDoorSlamSound");
		assertFalse(veh.consumePendingDoorSlamSound(), "slam sound flag must be consumed once");

		// 2. Hard braking (+Z deceleration from forward motion) swings a partially open door WIDER open!
		VehicleClientEntity brakeVeh = new VehicleClientEntity(
			new VehicleSpawn(92, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			1000L, 1_000_000_000L
		);
		brakeVeh.setCabDoorOpen(true, true);
		brakeVeh.stepDoorAnimations(0.14f, 1140L); // partially open (~30 deg)
		brakeVeh.applyCabDoorImpulse(true, -brakeVeh.leftDoorAngVelRadS()); // stop angular velocity at ajar angle
		float beforeBrakeProg = brakeVeh.leftDoorProgress();
		assertTrue(beforeBrakeProg > 0.25f && beforeBrakeProg < 0.75f, "expected ajar door, got " + beforeBrakeProg);
		brakeVeh.applyState(vehicleStateVel(92, 1, 0.0, 0.0f, 0.0f, -12.0f), 1150L, 1_150_000_000L);
		long btMs = 1150L;
		float bvz = -12.0f;
		double bz = 0.0;
		for (int tick = 2; tick <= 12; tick++) {
			bvz = Math.min(0.0f, bvz + 0.65f); // +13 m/s^2 braking deceleration
			bz += bvz * 0.05;
			btMs += 50L;
			brakeVeh.applyState(vehicleStateVel(92, tick, bz, 0.0f, 0.0f, bvz), btMs, btMs * 1_000_000L);
			brakeVeh.stepDoorAnimations(0.05f, btMs);
		}
		assertTrue(brakeVeh.leftDoorProgress() > beforeBrakeProg + 0.20f,
			"braking must swing ajar door wider open: before=" + beforeBrakeProg + " after=" + brakeVeh.leftDoorProgress());

		// 3. Direct applyCabDoorImpulse and on-foot player-vs-open-door bump slam an open door shut!
		ClientWorldState world = new ClientWorldState();
		long frameNs = 5_000_000_000L;
		world.apply(new VehicleSpawn(93, "bm21_grad", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f), 5000L, frameNs);
		VehicleClientEntity bumpVeh = world.vehicle(93).orElseThrow();
		bumpVeh.setCabDoorOpen(true, true);
		for (int i = 1; i <= 15; i++) {
			bumpVeh.stepDoorAnimations(0.05f, 5000L + i * 50L);
		}
		InterpolatedVehiclePose openPose = Sector0WorldRenderer.interpolatePoseNs(bumpVeh, gradAssets, frameNs);
		var doorObb = VehicleCollisionHelper.buildOpenCabDoorObb(openPose, gradAssets.geo(), "door_left").orElseThrow();
		// Walk rearward (+Z) directly into the open left door panel -> applies closing angular velocity impulse!
		double px = doorObb.cx();
		double pz = doorObb.cz() - 0.10;
		double[] resolved = VehicleCollisionHelper.resolvePlayerMovement(
			px - 0.30, 64.0, pz - 0.30,
			px + 0.30, 65.8, pz + 0.30,
			0.0, 0.0, 0.25,
			0.6f, true, world, registry, frameNs
		);
		assertTrue(resolved[2] > 0.10 && resolved[2] < 0.25, "bumping open door gives light yielding resistance without snagging");
		assertTrue(bumpVeh.leftDoorAngVelRadS() < -0.5f,
			"walking rearward into open left door must impart negative (closing) angular velocity, got " + bumpVeh.leftDoorAngVelRadS());

		// Stronger closing impulse slams the door cleanly shut and latches it with clank.
		bumpVeh.applyCabDoorImpulse(true, -6.5f);
		for (int i = 1; i <= 20 && !bumpVeh.isCabDoorLatched(true); i++) {
			bumpVeh.stepDoorAnimations(0.05f, 6000L + i * 50L);
		}
		assertTrue(bumpVeh.isCabDoorLatched(true), "strong closing bump impulse must slam door shut and latch");
		assertTrue(bumpVeh.consumePendingDoorSlamSound());
	}

	private static VehicleState vehicleStateVel(int id, int tick, double zPos, float vx, float vy, float vz) {
		return new VehicleState(
			id, tick, new double[] {0.0, 64.0, zPos}, new float[] {vx, vy, vz},
			0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[3], new float[3], 0f, 0f, 0f, 0f,
			new float[0], Optional.empty(), 1.0f, Optional.empty(),
			0, 0, 40, 0, 0, 0, 0x07, List.of(), 0,
			new int[] {40}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
		);
	}

	@Test
	void solvesFrontSprocketPzh2000TrackWithoutFigureEightCrossing() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleSpec pzh = registry.get("pzh_2000").spec();
		var left = pzh.tracksLeft();
		assertTrue(left.sprocketCenter()[2] < left.idlerCenter()[2], "PzH 2000 must have front sprocket (sz < iz)");

		float[] neutral = new float[left.roadwheelCenters().size()];
		List<TrackLinkPose> links = TrackSplineSolver.solve(left, neutral, 0.0f);
		float perimeter = links.size() * left.link().linkSpacing();
		assertTrue(perimeter > 220.0f && perimeter < 300.0f,
			"PzH 2000 track perimeter must be realistic (no X-crossing double-run), got " + perimeter + "u (" + links.size() + " links)");

		// Verify continuous closed loop (zero diagonal X-crossing jumps) and monotonic +Z lower roadwheel run!
		float maxStep = left.link().linkSpacing() * 1.15f;
		for (int i = 0; i < links.size(); i++) {
			TrackLinkPose a = links.get(i);
			TrackLinkPose b = links.get((i + 1) % links.size());
			float stepDist = (float) Math.hypot(b.z() - a.z(), b.y() - a.y());
			assertTrue(stepDist <= maxStep,
				"adjacent track links must stay spaced cleanly around closed loop, step=" + stepDist + " a=" + a + " b=" + b);
			if (Math.abs(a.z()) < 35.0f) {
				assertTrue(a.y() < 5.0f || a.y() > 14.0f,
					"front-sprocket track must not cross diagonally through mid-chassis height, got " + a);
			}
		}
		float prevLowerZ = Float.NEGATIVE_INFINITY;
		int lowerCount = 0;
		for (TrackLinkPose link : links) {
			if (link.y() >= 4.5f) {
				break;
			}
			assertTrue(link.z() >= prevLowerZ - 1e-4f,
				"lower roadwheel links must advance monotonically in +Z, prev=" + prevLowerZ + " curr=" + link.z());
			prevLowerZ = link.z();
			lowerCount++;
		}
		assertTrue(lowerCount >= 20, "expected continuous lower roadwheel run, got " + lowerCount);
	}

	@Test
	void trackSplineLongTravelDistanceAvoidsPhaseTeleportAndLinkPopping() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleSpec spec = registry.get("m1a2_sepv3_abrams").spec();
		var side = spec.tracksLeft();
		int wheelCount = side.roadwheelCenters().size();

		for (float travelDistance : new float[] { 5000.0f, 8500.0f }) {
			float[] offsets = new float[wheelCount];
			List<TrackLinkPose> rest = TrackSplineSolver.solve(side, offsets, travelDistance);
			List<TrackLinkPose> prev = rest;

			// Gradually compress front wheels and droop rear wheels across 20 steps at 20-32+ revolutions.
			for (int step = 1; step <= 20; step++) {
				float frac = step / 20.0f;
				offsets[0] = 5.0f * frac;
				offsets[1] = 4.0f * frac;
				offsets[2] = 3.0f * frac;
				offsets[4] = -2.5f * frac;
				offsets[5] = -3.5f * frac;
				offsets[6] = -4.0f * frac;
				List<TrackLinkPose> cur = TrackSplineSolver.solve(side, offsets, travelDistance);
				assertEquals(rest.size(), cur.size(), "link count must remain constant under compression at step " + step);

				float maxStepShift = 0.0f;
				for (int k = 0; k < cur.size(); k++) {
					TrackLinkPose a = prev.get(k);
					TrackLinkPose b = cur.get(k);
					float d = (float) Math.hypot(b.z() - a.z(), b.y() - a.y());
					maxStepShift = Math.max(maxStepShift, d);
				}
				assertTrue(
					maxStepShift < 0.5f,
					"link shift per compression increment at travelDistance=" + travelDistance
						+ " must stay < 0.5 u (no phase teleport), got " + maxStepShift + " at step " + step
				);
				prev = cur;
			}

			// Mid-chassis bump compression at 20-32+ revolutions must keep constant count and < 0.5 u upper-run shift
			// (old totalLen-modulo phase teleported > 6-11 u across 20-32 revolutions).
			float[] bumpOffsets = new float[wheelCount];
			bumpOffsets[1] = 2.0f;
			bumpOffsets[2] = 3.0f;
			bumpOffsets[3] = 1.5f;
			List<TrackLinkPose> bumped = TrackSplineSolver.solve(side, bumpOffsets, travelDistance);
			assertEquals(rest.size(), bumped.size(), "link count must stay constant over bump");
			float maxUpperShift = 0.0f;
			for (int k = 0; k < rest.size(); k++) {
				TrackLinkPose a = rest.get(k);
				TrackLinkPose b = bumped.get(k);
				if (a.y() > 16.0f) {
					float d = (float) Math.hypot(b.z() - a.z(), b.y() - a.y());
					maxUpperShift = Math.max(maxUpperShift, d);
				}
			}
			assertTrue(
				maxUpperShift < 0.5f,
				"upper return run must not teleport under bump compression at travelDistance=" + travelDistance
					+ ", got " + maxUpperShift
			);
		}
	}

	@Test
	void trackSplineIsSmoothAcrossSteepAdjacentWheelHeightDeltas() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleSpec spec = registry.get("m1a2_sepv3_abrams").spec();
		var side = spec.tracksLeft();
		int wheelCount = side.roadwheelCenters().size();

		// Sweep wheel #2 across absDy in [0.0 .. 4.0] relative to drooped wheel #3 (-2.0 u),
		// exercising both sag taper and steep tangent transitions across old absDy=1.0 and 2.5 thresholds.
		float[] offsets = new float[wheelCount];
		offsets[3] = -2.0f;
		offsets[2] = -2.0f;
		List<TrackLinkPose> prev = TrackSplineSolver.solve(side, offsets, 123.4f);

		float maxPosJump = 0.0f;
		float maxPitchJumpRad = 0.0f;
		for (int step = 1; step <= 80; step++) {
			offsets[2] = -2.0f + step * 0.05f;
			List<TrackLinkPose> cur = TrackSplineSolver.solve(side, offsets, 123.4f);
			assertEquals(prev.size(), cur.size(), "link count must stay constant during absDy sweep");
			for (int k = 0; k < cur.size(); k++) {
				TrackLinkPose a = prev.get(k);
				TrackLinkPose b = cur.get(k);
				float posJump = (float) Math.hypot(b.z() - a.z(), b.y() - a.y());
				float pitchDiff = (float) Math.abs(Math.atan2(
					Math.sin(b.pitchRad() - a.pitchRad()),
					Math.cos(b.pitchRad() - a.pitchRad())
				));
				maxPosJump = Math.max(maxPosJump, posJump);
				maxPitchJumpRad = Math.max(maxPitchJumpRad, pitchDiff);
			}
			prev = cur;
		}

		assertTrue(
			maxPosJump < 0.15f,
			"adjacent wheel absDy sweep [0..4] must have continuous link positions (no threshold snap), maxPosJump=" + maxPosJump
		);
		assertTrue(
			maxPitchJumpRad < 0.08f,
			"adjacent wheel absDy sweep [0..4] must have smooth link pitch (no discontinuity at absDy=1.0/2.5), maxPitchJumpRad="
				+ maxPitchJumpRad
		);
	}

	@Test
	void tacticalRadioModelHasAllInteractiveBones() throws IOException {
		Path assetDir = Path.of("../assets/equipment/tactical_radio");
		Path geoPath = assetDir.resolve("tactical_radio.geo.json");
		assertTrue(Files.isRegularFile(geoPath), "missing tactical_radio.geo.json at " + geoPath);

		GeoModel geo = GeoModelLoader.parse(Files.readString(geoPath, StandardCharsets.UTF_8));
		assertEquals("geometry.tactical_radio", geo.identifier());
		assertEquals(256, geo.textureWidth());
		assertEquals(256, geo.textureHeight());
		assertTrue(geo.totalCubes() >= 90, "expected detailed tactical_radio (>= 90 cubes), got " + geo.totalCubes());

		List<String> requiredBones = List.of(
			"root",
			"body",
			"antenna",
			"screen_glass",
			"led_status",
			"knob_freq",
			"knob_vol",
			"btn_power_side",
			"btn_ptt_side",
			"btn_step_minus",
			"btn_step_plus",
			"btn_scan",
			"btn_squelch"
		);
		for (String boneName : requiredBones) {
			assertTrue(geo.findBone(boneName).isPresent(), "missing required bone: " + boneName);
		}
		assertEquals(requiredBones.size(), geo.bones().size(), "expected exact 13 bones in tactical_radio");

		float minX = Float.POSITIVE_INFINITY, minY = Float.POSITIVE_INFINITY, minZ = Float.POSITIVE_INFINITY;
		float maxX = Float.NEGATIVE_INFINITY, maxY = Float.NEGATIVE_INFINITY, maxZ = Float.NEGATIVE_INFINITY;
		Matrix4f mirrorScale = new Matrix4f().scaling(-1.0f / 16.0f, 1.0f / 16.0f, 1.0f / 16.0f);
		for (GeoBone bone : geo.bones()) {
			for (float p : bone.pivot()) {
				assertTrue(Float.isFinite(p), "non-finite pivot in bone " + bone.name());
			}
			for (BakedQuad quad : bone.quads()) {
				assertOutwardCcwWinding(quad, mirrorScale);
				for (BakedVertex v : quad.vertices()) {
					assertTrue(Float.isFinite(v.x()) && Float.isFinite(v.y()) && Float.isFinite(v.z()));
					assertTrue(Float.isFinite(v.u()) && Float.isFinite(v.v()));
					minX = Math.min(minX, v.x());
					minY = Math.min(minY, v.y());
					minZ = Math.min(minZ, v.z());
					maxX = Math.max(maxX, v.x());
					maxY = Math.max(maxY, v.y());
					maxZ = Math.max(maxZ, v.z());
				}
			}
		}
		assertTrue(Float.isFinite(minX) && maxX > minX && maxY > minY && maxZ > minZ, "model bounds must be valid and non-empty");

		Path pngPath = assetDir.resolve("tactical_radio.png");
		assertTrue(Files.isRegularFile(pngPath), "missing tactical_radio.png at " + pngPath);
		BufferedImage tex = ImageIO.read(pngPath.toFile());
		assertEquals(256, tex.getWidth());
		assertEquals(256, tex.getHeight());
		for (int y = 0; y < tex.getHeight(); y++) {
			for (int x = 0; x < tex.getWidth(); x++) {
				int alpha = (tex.getRGB(x, y) >>> 24) & 0xFF;
				assertEquals(255, alpha, "expected opaque pixel at (" + x + "," + y + ")");
			}
		}

		Path animPath = assetDir.resolve("tactical_radio.animation.json");
		assertTrue(Files.isRegularFile(animPath), "missing tactical_radio.animation.json at " + animPath);
		JsonObject animRoot = JsonParser.parseString(Files.readString(animPath, StandardCharsets.UTF_8)).getAsJsonObject();
		JsonObject animations = animRoot.getAsJsonObject("animations");
		Set<String> animKeys = animations.keySet();
		for (String requiredAnim : List.of("idle_sway", "ptt_press", "power_toggle")) {
			assertTrue(
				animKeys.stream().anyMatch(k -> k.equals(requiredAnim) || k.endsWith("." + requiredAnim)),
				"missing required animation: " + requiredAnim + " in " + animKeys
			);
		}
	}

	@Test
	void parsesMlrsCabRadioSpecsAndEwJammerDomeGeo() throws IOException {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		assertNull(registry.get("m1a2_sepv3_abrams").spec().cabRadio(),
			"vehicles without cab_radio must parse with null cabRadio()");

		VehicleAssets grad = registry.get("bm21_grad");
		CabRadioDef gradRadio = grad.spec().cabRadio();
		assertNotNull(gradRadio, "bm21_grad must parse cab_radio");
		assertEquals("cab", gradRadio.parentBone());
		assertEquals("radio_panel", gradRadio.panelBone());
		assertEquals(CabRadioStyle.RU_ANALOG_AMBER, gradRadio.style());
		assertArrayEquals(new float[] {0.0f, 30.5f, -25.0f}, gradRadio.centerU(), 1e-5f);
		assertArrayEquals(new float[] {3.5f, 1.8f, 1.1f}, gradRadio.halfExtentsU(), 1e-5f);
		assertArrayEquals(new float[] {0.0f, 0.12f, 1.0f}, gradRadio.facingDir(), 1e-5f);

		VehicleAssets himars = registry.get("m142_himars");
		CabRadioDef himarsRadio = himars.spec().cabRadio();
		assertNotNull(himarsRadio, "m142_himars must parse cab_radio");
		assertEquals("cab", himarsRadio.parentBone());
		assertEquals("radio_panel", himarsRadio.panelBone());
		assertEquals(CabRadioStyle.USA_TACTICAL_GREEN, himarsRadio.style());
		assertArrayEquals(new float[] {-7.2f, 30.8f, -47.1f}, himarsRadio.centerU(), 1e-5f);
		assertArrayEquals(new float[] {3.4f, 1.9f, 1.1f}, himarsRadio.halfExtentsU(), 1e-5f);
		assertArrayEquals(new float[] {0.0f, 0.12f, 1.0f}, himarsRadio.facingDir(), 1e-5f);

		for (VehicleAssets va : List.of(grad, himars)) {
			GeoModel geo = va.geo();
			Map<String, Matrix4f> rest = VehicleRigSolver.solveHullLocalBones(geo, va.spec(), RigPose.rest());
			GeoBone panel = geo.findBone("radio_panel").orElseThrow();
			assertEquals("cab", panel.parent());
			assertFalse(panel.quads().isEmpty());
			for (String childName : List.of("radio_knob_vol", "radio_knob_tune", "radio_led")) {
				GeoBone child = geo.findBone(childName).orElseThrow();
				assertEquals("radio_panel", child.parent());
				assertFalse(child.quads().isEmpty());
			}
			for (String boneName : List.of("radio_panel", "radio_knob_vol", "radio_knob_tune", "radio_led")) {
				for (BakedQuad q : geo.findBone(boneName).orElseThrow().quads()) {
					assertOutwardCcwWinding(q, rest.get(boneName));
				}
			}
		}

		// Invalid cab_radio fields must be rejected cleanly.
		String gradJson = Files.readString(Path.of("../assets/vehicles/bm21_grad/bm21_grad.sector0.json"), StandardCharsets.UTF_8);
		JsonObject badExtentJson = JsonParser.parseString(gradJson).getAsJsonObject();
		badExtentJson.getAsJsonObject("cab_radio").getAsJsonArray("half_extents_u").set(0, new com.google.gson.JsonPrimitive(0.0f));
		assertThrows(IllegalArgumentException.class, () -> VehicleSpecLoader.parse(badExtentJson.toString()));
		JsonObject badDirJson = JsonParser.parseString(gradJson).getAsJsonObject();
		var zeroDir = new com.google.gson.JsonArray();
		zeroDir.add(0.0f);
		zeroDir.add(0.0f);
		zeroDir.add(0.0f);
		badDirJson.getAsJsonObject("cab_radio").add("facing_dir", zeroDir);
		assertThrows(IllegalArgumentException.class, () -> VehicleSpecLoader.parse(badDirJson.toString()));

		// ew_jammer_dome model in assets/equipment and packaged classpath resources.
		Path ewDir = Path.of("../assets/equipment/ew_jammer_dome");
		Path ewGeoPath = ewDir.resolve("ew_jammer_dome.geo.json");
		assertTrue(Files.isRegularFile(ewGeoPath), "missing ew_jammer_dome.geo.json at " + ewGeoPath);
		GeoModel ewGeo = GeoModelLoader.parse(Files.readString(ewGeoPath, StandardCharsets.UTF_8));
		assertEquals("geometry.ew_jammer_dome", ewGeo.identifier());
		assertEquals(256, ewGeo.textureWidth());
		assertEquals(256, ewGeo.textureHeight());
		assertEquals(145, ewGeo.totalCubes());
		for (String bone : List.of("root", "chassis", "mag_base", "handle", "led_status", "dome_fl", "dome_fr", "dome_rl", "dome_rr")) {
			assertTrue(ewGeo.findBone(bone).isPresent(), "missing ew_jammer_dome bone: " + bone);
		}
		Matrix4f mirrorScale = new Matrix4f().scaling(-1.0f / 16.0f, 1.0f / 16.0f, 1.0f / 16.0f);
		for (GeoBone b : ewGeo.bones()) {
			for (BakedQuad q : b.quads()) {
				assertOutwardCcwWinding(q, mirrorScale);
			}
		}

		// Verify client/build.gradle packages equipment geo & png into assets/sector0/equipment_models
		// (avoiding Minecraft 26.4 EquipmentAssetManager collision on assets/sector0/equipment/) and excludes .bbmodel.
		try (var ewClasspathGeo = getClass().getResourceAsStream("/assets/sector0/equipment_models/ew_jammer_dome/ew_jammer_dome.geo.json");
			 var ewClasspathPng = getClass().getResourceAsStream("/assets/sector0/equipment_models/ew_jammer_dome/ew_jammer_dome.png");
			 var trClasspathGeo = getClass().getResourceAsStream("/assets/sector0/equipment_models/tactical_radio/tactical_radio.geo.json")) {
			assertNotNull(ewClasspathGeo, "ew_jammer_dome.geo.json must be packaged in assets/sector0/equipment_models");
			assertNotNull(ewClasspathPng, "ew_jammer_dome.png must be packaged in assets/sector0/equipment_models");
			assertNotNull(trClasspathGeo, "tactical_radio.geo.json must be packaged in assets/sector0/equipment_models");
		}
		assertNull(getClass().getResourceAsStream("/assets/sector0/equipment/ew_jammer_dome/ew_jammer_dome.geo.json"),
			"must not package under vanilla assets/sector0/equipment/ namespace");
		assertNull(getClass().getResourceAsStream("/assets/sector0/equipment/tactical_radio/tactical_radio.geo.json"),
			"must not package under vanilla assets/sector0/equipment/ namespace");
		assertNull(getClass().getResourceAsStream("/assets/sector0/equipment_models/ew_jammer_dome/ew_jammer_dome.bbmodel"),
			".bbmodel must be excluded from packaged equipment resources");

		EquipmentAssetRegistry eqReg = new EquipmentAssetRegistry();
		EquipmentAssets radioAssets = eqReg.get(EquipmentAssetRegistry.ID_TACTICAL_RADIO);
		EquipmentAssets ewAssets = eqReg.get(EquipmentAssetRegistry.ID_EW_JAMMER_DOME);
		assertEquals("equipment_models/tactical_radio/tactical_radio.png", radioAssets.textureId().getPath());
		assertEquals("equipment_models/ew_jammer_dome/ew_jammer_dome.png", ewAssets.textureId().getPath());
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

	private static void assertArmCuboidsInsideCabX(
		String tag,
		Sector0WorldRenderer.DriverCabPose pose,
		float[] safeArmHullX,
		float armW,
		float armD,
		float cabOuterHalfWidthM
	) {
		Vector3f[] shoulders = {pose.leftShoulderHullM(), pose.rightShoulderHullM()};
		Vector3f[] grips = {pose.leftGripHullM(), pose.rightGripHullM()};
		boolean[] isLeft = {true, false};
		for (int i = 0; i < 2; i++) {
			Vector3f elbow = Sector0WorldRenderer.solveClampedTwoBoneElbow(
				shoulders[i], grips[i],
				Sector0WorldRenderer.defaultCabElbowPole(isLeft[i]),
				Sector0WorldRenderer.DRIVER_ARM_UPPER_LEN_M,
				Sector0WorldRenderer.DRIVER_ARM_FORE_LEN_M,
				safeArmHullX
			);
			for (Vector3f c : Sector0WorldRenderer.computeLimbCuboidCornersHullM(
				shoulders[i], elbow, armW, armD, Sector0WorldRenderer.CAB_UPPER_ARM_TIP_EXT_M
			)) {
				assertTrue(Math.abs(c.x) < cabOuterHalfWidthM,
					tag + " upper-arm corner clips closed cab door: |x|=" + Math.abs(c.x) + " >= " + cabOuterHalfWidthM);
			}
			for (Vector3f c : Sector0WorldRenderer.computeLimbCuboidCornersHullM(
				elbow, grips[i], armW, armD, Sector0WorldRenderer.CAB_FOREARM_TIP_EXT_M
			)) {
				assertTrue(Math.abs(c.x) < cabOuterHalfWidthM,
					tag + " forearm corner clips closed cab door: |x|=" + Math.abs(c.x) + " >= " + cabOuterHalfWidthM);
			}
		}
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

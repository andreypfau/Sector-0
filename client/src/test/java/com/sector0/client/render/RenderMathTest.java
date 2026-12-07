package com.sector0.client.render;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.mojang.blaze3d.pipeline.RenderPipeline;
import com.mojang.blaze3d.vertex.DefaultVertexFormat;
import com.mojang.renderpearl.api.pipeline.BlendFunction;
import com.mojang.renderpearl.api.pipeline.CompareOp;
import com.mojang.renderpearl.api.pipeline.PrimitiveTopology;
import com.sector0.client.input.OpticsState.FirstPersonOpticRole;
import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.TrackSplineSolver;
import com.sector0.client.model.TrackSplineSolver.TrackLinkPose;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.TurretDetach;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleState;
import com.sector0.client.render.HeadlightProjector.LightQuad;
import com.sector0.client.render.Sector0WorldRenderer.TracerSegment;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.DetachedTurretSim;
import com.sector0.client.state.DetachedTurretSim.SolidBlockQuery;
import com.sector0.client.state.VehicleClientEntity;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.client.renderer.oit.OitStage;
import net.minecraft.client.renderer.rendertype.RenderType;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class RenderMathTest {

	@Test
	void interpolatesAnglesAcrossPiBoundaryAlongShortestArc() {
		float midPos = InterpolationMath.lerpAngleRad(3.10f, -3.10f, 0.5f);
		assertTrue(Math.abs(midPos) > 3.0f, "expected wrap across pi, got " + midPos);

		float midNeg = InterpolationMath.lerpAngleRad(-3.10f, 3.10f, 0.5f);
		assertTrue(Math.abs(midNeg) > 3.0f, "expected wrap across -pi, got " + midNeg);

		assertEquals(0.0f, InterpolationMath.lerpAngleRad(Float.NaN, 1.0f, 0.5f), 1e-6f);
		assertEquals(1.0f, InterpolationMath.lerpAngleRad(1.0f, 2.0f, 0.0f), 1e-6f);
		assertEquals(2.0f, InterpolationMath.lerpAngleRad(1.0f, 2.0f, 1.0f), 1e-6f);

		Quaternionf rot90 = InterpolationMath.chassisRotationYXZ((float) (Math.PI / 2.0), 0.0f, 0.0f);
		Vector3f fwd = rot90.transform(new Vector3f(0.0f, 0.0f, -1.0f));
		assertEquals(-1.0f, fwd.x, 1e-5f);
		assertEquals(0.0f, fwd.z, 1e-5f);

		assertEquals(0.5f, InterpolationMath.snapshotAlpha(1000L, 1050L, 1075L), 1e-5f);
		assertEquals(1.0f, InterpolationMath.snapshotAlpha(1000L, 1000L, 1020L), 1e-5f);
		assertEquals(0.4f, InterpolationMath.snapshotAlphaNs(100_000_000L, 150_000_000L, 120_000_000L), 1e-5f);
		assertEquals(1.0f, InterpolationMath.snapshotAlphaNs(100_000_000L, 100_000_000L, 120_000_000L), 1e-5f);
		assertEquals(-170.0f, InterpolationMath.wrapDegrees(190.0f), 1e-4f);
		assertEquals(170.0f, InterpolationMath.wrapDegrees(-190.0f), 1e-4f);
		float damp = InterpolationMath.expSmoothingAlpha(16.0f, 0.016f);
		assertTrue(damp > 0.15f && damp < 0.35f, "expected 16 Hz 16ms damping alpha ~0.226, got " + damp);
	}

	@Test
	void preservesSubMillimeterPrecisionAtFarWorldCoordinates() {
		double lerped = InterpolationMath.lerp(100_000.125, 100_000.625, 0.5f);
		assertEquals(0.375, lerped - 100_000.0, 1e-6);
	}

	@Test
	void thermalGlowTransitionsFromOffToCherryToBrightOrange() {
		assertEquals(0.0f, ThermalGlowColor.glowAlpha(0.10f), 1e-6f);
		assertEquals(0, ThermalGlowColor.glowArgb(0.10f));
		assertEquals(0, ThermalGlowColor.glowArgb(0.15f));
		assertEquals(0.0f, ThermalGlowColor.glowAlpha(Float.NaN), 1e-6f);
		assertEquals(0, ThermalGlowColor.glowArgb(Float.NaN));

		assertTrue(ThermalGlowColor.glowAlpha(0.50f) > 0.25f);

		int cherry = ThermalGlowColor.glowArgb(0.40f);
		int cherryR = (cherry >>> 16) & 0xFF;
		int cherryG = (cherry >>> 8) & 0xFF;
		assertTrue(cherryR > cherryG * 3, "expected red to dominate green at 0.40 heat, r=" + cherryR + " g=" + cherryG);

		int hot = ThermalGlowColor.glowArgb(0.90f);
		int hotR = (hot >>> 16) & 0xFF;
		int hotG = (hot >>> 8) & 0xFF;
		assertEquals(255, hotR);
		assertTrue(hotG > 130, "expected green to rise toward bright orange at 0.90 heat, g=" + hotG);

		int whiteHot = ThermalGlowColor.glowArgb(1.0f);
		assertEquals(0xFFB84D, whiteHot & 0x00FFFFFF);
	}

	@Test
	void detachedTurretLaunchesTumblesAndComesToRestOnFlatGround() {
		SolidBlockQuery flatFloor = (x, y, z) -> y < -60;
		DetachedTurretSim sim = new DetachedTurretSim(
			10.0, -58.5, -20.0,
			1.0f, 12.0f, -0.5f,
			2.4f, 1.3f, -2.1f,
			0.2f, 0.0f, 0.0f
		);

		double maxY = sim.y();
		Quaternionf initialRot = new Quaternionf(sim.rotation());
		boolean rotated = false;
		for (int i = 0; i < 200; i++) {
			sim.step(0.05f, flatFloor);
			maxY = Math.max(maxY, sim.y());
			if (!rotated && Math.abs(sim.rotation().dot(initialRot)) < 0.95f) {
				rotated = true;
			}
			if (sim.resting()) {
				break;
			}
		}

		assertTrue(maxY > -53.0, "expected turret to launch upward before falling, maxY=" + maxY);
		assertTrue(rotated, "expected turret to tumble while airborne");
		assertTrue(sim.resting(), "expected turret to come to rest within 10s");
		for (double[] corner : sim.worldSamplePoints()) {
			assertTrue(
				corner[1] >= -60.0 - 0.02,
				"all 8 OBB corners + 2 barrel points must stay above y=-60 floor, got y=" + corner[1]
			);
		}

		ClientWorldState world = new ClientWorldState();
		world.apply(new VehicleSpawn(
			1, "m1a2_sepv3_abrams", new double[] {10.0, -60.0, -20.0},
			0f, 0f, 0f, 0.4f, 0.05f, 0f, 0f
		), 100L);
		world.apply(new VehicleState(
			1, 1, new double[] {10.0, -60.0, -20.0}, new float[3],
			0f, 0f, 0f, 0.4f, 0.05f, 0f, 0f,
			(byte) 0, 800f, new float[7], new float[7], 0f, 0f, 0f, 0f,
			new float[] {0f, 0f, 0f}, Optional.empty(), 1f, Optional.empty(),
			Sector0Flags.FLAG_TURRET_DETACHED | Sector0Flags.FLAG_KNOCKED_OUT,
			0, 0, 0, 0, 0, 0, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0f, Optional.empty()
		), 150L);
		world.apply(new TurretDetach(
			1, new double[] {10.0, -58.5, -20.0},
			new float[] {1.0f, 12.0f, -0.5f},
			new float[] {2.4f, 1.3f, -2.1f},
			0.4f, 0.05f, 0.0f
		), 160L);

		VehicleClientEntity vehicle = world.vehicle(1).orElseThrow();
		assertTrue(vehicle.isTurretDetached());
		assertTrue(vehicle.detachedTurretSim().isPresent());

		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			assets.geo(), assets.spec(),
			new RigPose(0.4f, 0.05f, 0f, 0f, new float[7], new float[7], 0f, 0f, vehicle.isTurretDetached())
		);
		assertFalse(hullBones.containsKey("turret"), "attached turret must be hidden when detached");

		double initialDetachedY = vehicle.detachedTurretSim().orElseThrow().y();
		world.tick(0.05f, flatFloor);
		assertTrue(vehicle.detachedTurretSim().orElseThrow().y() > initialDetachedY);
	}

	@Test
	void detachedTurretCollidesAllCornersAndBarrelAgainstVerticalWallWithoutSinking() {
		// Floor at y < 0 plus vertical stone wall at x >= 4 (y >= 0).
		SolidBlockQuery floorAndWall = (x, y, z) -> y < 0 || x >= 4;
		DetachedTurretSim sim = new DetachedTurretSim(
			1.5, 2.0, 0.0,
			8.0f, 4.0f, 0.0f,
			0.5f, 0.8f, -0.4f,
			0.0f, 0.0f, 0.0f
		);
		for (int i = 0; i < 160; i++) {
			sim.step(0.05f, floorAndWall);
			if (sim.resting()) {
				break;
			}
		}
		assertTrue(sim.x() < 3.5, "turret center must bounce off wall at x=4, got x=" + sim.x());
		for (double[] pt : sim.worldSamplePoints()) {
			assertTrue(pt[1] >= -0.05, "sample point sank below floor: y=" + pt[1]);
			assertTrue(pt[0] <= 4.15, "sample point penetrated deep into wall at x=4: x=" + pt[0]);
		}
	}

	@Test
	void headlightProjectorBuildsForwardConesAndUpwardGroundPools() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			assets.geo(), assets.spec(), RigPose.rest()
		);
		SolidBlockQuery flatGround = (x, y, z) -> y < 64;

		List<LightQuad> quads = HeadlightProjector.project(
			assets.spec().headlights(),
			hullBones,
			0.0, 64.0, 0.0,
			new Quaternionf(),
			0.0, 66.0, 4.0,
			flatGround
		);

		assertTrue(quads.size() >= 16, "expected cone and ground pool quads, got " + quads.size());
		boolean sawForwardCone = false;
		boolean sawGroundPool = false;
		for (LightQuad q : quads) {
			if (q.z1() < -10.0f || q.z2() < -10.0f) {
				sawForwardCone = true;
			}
			// Ground pools sit just above y = 64 => camRelY ~= 64 - 66 = -2.0.
			if (Math.abs(q.y0() - (-1.975f)) < 0.05f && Math.abs(q.y1() - (-1.975f)) < 0.05f) {
				Vector3f e1 = new Vector3f(q.x1() - q.x0(), q.y1() - q.y0(), q.z1() - q.z0());
				Vector3f e2 = new Vector3f(q.x2() - q.x0(), q.y2() - q.y0(), q.z2() - q.z0());
				Vector3f normal = e1.cross(e2, new Vector3f());
				if (normal.lengthSquared() > 1e-8f) {
					assertTrue(normal.y > 0.0f, "ground pool quad must face upward (+Y CCW), got " + normal);
					sawGroundPool = true;
				}
			}
		}
		assertTrue(sawForwardCone, "expected forward headlight beam extending along -Z");
		assertTrue(sawGroundPool, "expected ground illumination pool on y=64 terrain");
	}

	@Test
	void trackLinksPreserveOutwardCcwWindingAndNormalsUnderChassisRotation() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		float invU = 1.0f / assets.spec().unitsPerMeter();
		Quaternionf chassisRot = InterpolationMath.chassisRotationYXZ(0.75f, -0.12f, 0.08f);
		Matrix4f chassisMat = new Matrix4f().rotate(chassisRot);

		List<TrackLinkPose> poses = TrackSplineSolver.solve(assets.spec().tracksLeft(), new float[7], 1.5f);
		assertFalse(poses.isEmpty());
		TrackLinkPose sample = poses.get(poses.size() / 2);
		Matrix4f linkMat = new Matrix4f(chassisMat)
			.scale(-invU, invU, invU)
			.translate(sample.x(), sample.y(), sample.z())
			.rotateX(sample.pitchRad());

		for (BakedQuad quad : assets.leftLinkQuads()) {
			Vector3f v0 = linkMat.transformPosition(new Vector3f(quad.v0().x(), quad.v0().y(), quad.v0().z()));
			Vector3f v1 = linkMat.transformPosition(new Vector3f(quad.v1().x(), quad.v1().y(), quad.v1().z()));
			Vector3f v2 = linkMat.transformPosition(new Vector3f(quad.v2().x(), quad.v2().y(), quad.v2().z()));
			Vector3f cross = v1.sub(v0, new Vector3f()).cross(v2.sub(v0, new Vector3f())).normalize();
			Vector3f normal = linkMat.transformDirection(new Vector3f(quad.nx(), quad.ny(), quad.nz())).normalize();
			assertTrue(cross.dot(normal) > 0.99f, "track link winding/normal mismatch, dot=" + cross.dot(normal));
		}

		// Verify Sector0WorldRenderer's conformal normal matrix formula matches outward CCW cross product on hull bones.
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			assets.geo(), assets.spec(), RigPose.rest()
		);
		float u = assets.spec().unitsPerMeter();
		org.joml.Matrix3f chassisNorm = new org.joml.Matrix3f().rotate(chassisRot);
		for (var bone : assets.geo().bones()) {
			Matrix4f boneHullMat = hullBones.get(bone.name());
			if (boneHullMat == null) {
				continue;
			}
			Matrix4f worldMat = new Matrix4f(chassisMat).mul(boneHullMat);
			org.joml.Matrix3f normalMat = new org.joml.Matrix3f(chassisNorm)
				.mul(new org.joml.Matrix3f(boneHullMat))
				.scale(u);
			for (BakedQuad quad : bone.quads()) {
				Vector3f v0 = worldMat.transformPosition(new Vector3f(quad.v0().x(), quad.v0().y(), quad.v0().z()));
				Vector3f v1 = worldMat.transformPosition(new Vector3f(quad.v1().x(), quad.v1().y(), quad.v1().z()));
				Vector3f v2 = worldMat.transformPosition(new Vector3f(quad.v2().x(), quad.v2().y(), quad.v2().z()));
				Vector3f cross = v1.sub(v0, new Vector3f()).cross(v2.sub(v0, new Vector3f())).normalize();
				Vector3f normal = normalMat.transform(new Vector3f(quad.nx(), quad.ny(), quad.nz()));
				assertEquals(1.0f, normal.length(), 1e-4f);
				assertTrue(cross.dot(normal) > 0.99f, "hull bone normal mismatch in " + bone.name());
			}
		}
	}

	@Test
	void additiveNoDepthRenderTypeDisablesDepthWritesForClassicAndOitStages() {
		RenderPipeline classic = Sector0WorldRenderer.additiveNoDepthPipeline(null);
		assertFalse(classic.getDepthStencilState().writeDepth(), "classic additive pipeline must not write depth");
		assertEquals(CompareOp.GREATER_THAN_OR_EQUAL, classic.getDepthStencilState().depthTest());
		assertEquals(PrimitiveTopology.QUADS, classic.getPrimitiveTopology());
		assertEquals(DefaultVertexFormat.POSITION_COLOR, classic.getVertexFormatBinding(0));
		assertEquals(Optional.of(BlendFunction.LIGHTNING), classic.getColorTargetStates().getFirst().blendFunction());

		for (OitStage stage : OitStage.values()) {
			RenderPipeline oit = Sector0WorldRenderer.additiveNoDepthPipeline(stage);
			assertTrue(oit.getShaderDefines().flags().contains("OIT_ADDITIVE"));
			if (stage != OitStage.DEPTH_BOUNDS) {
				assertFalse(oit.getDepthStencilState().writeDepth(), stage + " must not write depth");
			}
		}

		RenderType rt = Sector0WorldRenderer.additiveNoDepthQuads();
		assertTrue(rt.hasBlending());
		assertTrue(rt.sortOnUpload());
		assertEquals(DefaultVertexFormat.POSITION_COLOR, rt.format());
		assertEquals(PrimitiveTopology.QUADS, rt.primitiveTopology());
	}

	@Test
	void tracerSegmentIsStrictlyForwardOnlyAndNeverExtendsBehindOrigin() {
		// Frame 0 / 0.05 m from muzzle: must be skipped so streak never pierces barrel/camera.
		TracerSegment tooClose = Sector0WorldRenderer.computeTracerSegment(
			10.0, 2.0, 0.0,
			10.0, 2.0, -0.05,
			0.0f, 0.0f, -1680.0f,
			120.0f
		);
		assertEquals(null, tooClose, "tracer within 0.12 m of muzzle must be skipped");

		// 1.5 m traveled: effective length clamped to 1.5 m, tail sits at origin (never behind!).
		TracerSegment shortShot = Sector0WorldRenderer.computeTracerSegment(
			10.0, 2.0, 0.0,
			10.0, 2.0, -1.5,
			0.0f, 0.0f, -1680.0f,
			120.0f
		);
		assertTrue(shortShot != null);
		assertEquals(1.5f, shortShot.effectiveLenM(), 1e-4f);
		assertEquals(0.0, shortShot.tailZ(), 1e-4, "tail must not extend behind origin z=0");

		// 25 m traveled: uses full desired 12.0 m streak length ahead of origin.
		TracerSegment longShot = Sector0WorldRenderer.computeTracerSegment(
			10.0, 2.0, 0.0,
			10.0, 2.0, -25.0,
			0.0f, 0.0f, -1680.0f,
			120.0f
		);
		assertTrue(longShot != null);
		assertEquals(12.0f, longShot.effectiveLenM(), 1e-4f);
		assertEquals(-13.0, longShot.tailZ(), 1e-4);
		assertTrue(longShot.haloHalfWidthM() > longShot.coreHalfWidthM());

		// Gravity-dropped trajectory: tail projection onto velocity direction must still be >= 0 from origin.
		TracerSegment curved = Sector0WorldRenderer.computeTracerSegment(
			0.0, 5.0, 0.0,
			0.0, 4.7, -3.0,
			0.0f, -60.0f, -800.0f,
			12.7f
		);
		assertTrue(curved != null);
		float spd = (float) Math.hypot(-60.0, -800.0);
		double projTail = (curved.tailY() - 5.0) * (-60.0 / spd) + (curved.tailZ() - 0.0) * (-800.0 / spd);
		assertTrue(projTail >= -1e-4, "tail projected behind origin plane: " + projTail);
	}

	@Test
	void vehicleRigSolverTranslatesBarrelAndRcwsRearwardAlongRecoilWithoutMovingHullOrTurretShell() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");

		Map<String, Matrix4f> rest = VehicleRigSolver.solveHullLocalBones(assets.geo(), assets.spec(), RigPose.rest());
		RigPose recoiled = new RigPose(
			0.0f, 0.0f, 0.0f, 0.0f,
			new float[7], new float[7], 0.0f, 0.0f,
			false, 5.5f, 0.6f, (float) (Math.PI / 2.0)
		);
		Map<String, Matrix4f> kicked = VehicleRigSolver.solveHullLocalBones(assets.geo(), assets.spec(), recoiled);

		float[] muzzleGeo = assets.spec().findWeapon("m256_120mm").orElseThrow().muzzlePos();
		Vector3f restMuzzle = rest.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		Vector3f kickMuzzle = kicked.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		assertEquals(5.5f / 16.0f, kickMuzzle.z - restMuzzle.z, 1e-4f, "barrel must recoil rearward (+Z)");
		assertEquals(restMuzzle.x, kickMuzzle.x, 1e-4f);
		assertEquals(restMuzzle.y, kickMuzzle.y, 1e-4f);

		// Hull, turret_shell, and gun_mantlet must not shift when barrel recoils.
		Vector3f hullRest = rest.get("hull_body").transformPosition(new Vector3f(0f, 15f, 0f));
		Vector3f hullKick = kicked.get("hull_body").transformPosition(new Vector3f(0f, 15f, 0f));
		assertEquals(0.0f, hullRest.distance(hullKick), 1e-5f);

		Vector3f shellRest = rest.get("turret_shell").transformPosition(new Vector3f(0f, 32f, -10f));
		Vector3f shellKick = kicked.get("turret_shell").transformPosition(new Vector3f(0f, 32f, -10f));
		assertEquals(0.0f, shellRest.distance(shellKick), 1e-5f);

		Vector3f mantletRest = rest.get("gun_mantlet").transformPosition(new Vector3f(0f, 32.8f, -28f));
		Vector3f mantletKick = kicked.get("gun_mantlet").transformPosition(new Vector3f(0f, 32.8f, -28f));
		assertEquals(0.0f, mantletRest.distance(mantletKick), 1e-5f);

		// RCWS recoil translates rcws_gun rearward by 0.6 / 16 m.
		float[] rcwsMuzzle = assets.spec().findWeapon("crows_m2").orElseThrow().muzzlePos();
		Vector3f rcwsRest = rest.get("rcws_gun").transformPosition(new Vector3f(rcwsMuzzle));
		Vector3f rcwsKick = kicked.get("rcws_gun").transformPosition(new Vector3f(rcwsMuzzle));
		assertEquals(0.6f / 16.0f, rcwsKick.z - rcwsRest.z, 1e-4f);

		// Elevated barrel recoils rearward AND downward along the pitched bore axis.
		RigPose pitchedRest = new RigPose(0f, 0.3f, 0f, 0f, new float[7], new float[7], 0f, 0f, false, 0.0f, 0.0f);
		RigPose pitchedKick = new RigPose(0f, 0.3f, 0f, 0f, new float[7], new float[7], 0f, 0f, false, 5.5f, 0.0f);
		Vector3f p0 = VehicleRigSolver.solveHullLocalBones(assets.geo(), assets.spec(), pitchedRest)
			.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		Vector3f p1 = VehicleRigSolver.solveHullLocalBones(assets.geo(), assets.spec(), pitchedKick)
			.get("barrel").transformPosition(new Vector3f(muzzleGeo));
		assertTrue(p1.z > p0.z + 0.25f && p1.y < p0.y - 0.08f, "elevated recoil must follow bore axis, p0=" + p0 + " p1=" + p1);
	}

	@Test
	void firstPersonOpticCullingHidesObstructingBarrelRoofAndRcwsBonesPerRole() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");

		// Gunner 1st-person hides turret shell, cheeks, mantlet, bustle, AND own 120mm barrel.
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "turret_shell"));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "cheek_left"));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "cheek_right"));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "gun_mantlet"));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "bustle"));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "barrel"));

		assertFalse(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "hull_body"));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "rcws_gun"));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForGunnerFirstPerson(assets.geo(), "commander_sight"));

		// Commander CITV 1st-person hides own sight housing, turret roof/cheeks/bustle, barrel, and RCWS roof clutter.
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "commander_sight", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "turret_shell", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "cheek_left", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "bustle", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "barrel", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "rcws_mount", FirstPersonOpticRole.COMMANDER));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "rcws_gun", FirstPersonOpticRole.COMMANDER));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "hull_body", FirstPersonOpticRole.COMMANDER));

		// RCWS 1st-person hides rcws_gun, rcws_mount, and rcws_base while preserving hull/turret/barrel.
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "rcws_gun", FirstPersonOpticRole.RCWS));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "rcws_mount", FirstPersonOpticRole.RCWS));
		assertTrue(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "rcws_base", FirstPersonOpticRole.RCWS));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "hull_body", FirstPersonOpticRole.RCWS));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "turret_shell", FirstPersonOpticRole.RCWS));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "barrel", FirstPersonOpticRole.RCWS));

		// 3rd-person (NONE) culls nothing.
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "barrel", FirstPersonOpticRole.NONE));
		assertFalse(Sector0WorldRenderer.shouldCullBoneForFirstPersonOptic(assets.geo(), "turret_shell", FirstPersonOpticRole.NONE));

		assertTrue(
			ThermalGlowColor.longitudinalBarrelHeat(0.6f, 0.72f) > ThermalGlowColor.longitudinalBarrelHeat(0.6f, 0.0f),
			"barrel thermal gradient should glow hotter toward mid-bore/muzzle than at mantlet"
		);
	}

	@Test
	void chaoticLowerTankDirtWeatheringBlendsLowerGeometryUnevenlyAndLeavesTurretClean() {
		int baseWhite = 0xFFFFFFFF;
		int mudRgb = 0x4E3824;
		int sandRgb = 0xC9B07A;

		// Negligible dirt level returns base tint unchanged.
		assertEquals(baseWhite, Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 0.01f, mudRgb, 10f, 6f, 10f, 42));

		// High turret geometry (geoMidY >= 24) stays completely clean even at full dirtLevel=1.0.
		assertEquals(baseWhite, Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 1.0f, mudRgb, 10f, 32f, -10f, 42));
		assertEquals(baseWhite, Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 1.0f, mudRgb, 10f, 24f, 0f, 42));

		// Lower track/hull geometry blends noticeably toward mud tint; lower Y gets heavier grime than upper fender.
		int lowTrack = Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 0.90f, mudRgb, 20f, 4f, 10f, 42);
		int upperFender = Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 0.90f, mudRgb, 20f, 20f, 10f, 42);
		assertTrue(((lowTrack >>> 16) & 0xFF) < 220, "lower track must darken toward mud tint, argb=0x" + Integer.toHexString(lowTrack));
		assertTrue(((lowTrack >>> 16) & 0xFF) < ((upperFender >>> 16) & 0xFF),
			"lower track must be dirtier than upper fender");
		assertEquals(0xFF, (lowTrack >>> 24) & 0xFF, "alpha channel must remain untouched");

		// Sand tint produces warm pale-tan weathering rather than dark mud.
		int sandTrack = Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 0.90f, sandRgb, 20f, 4f, 10f, 42);
		assertTrue(((sandTrack >>> 16) & 0xFF) > ((lowTrack >>> 16) & 0xFF), "sand grime must stay brighter than dark mud");

		// Chaotic spatial hash varies across neighboring lower hull patches.
		java.util.Set<Integer> distinctTints = new java.util.HashSet<>();
		for (int i = 0; i < 16; i++) {
			distinctTints.add(Sector0WorldRenderer.computeChaoticDirtTint(baseWhite, 0.85f, mudRgb, i * 6.0f, 8.0f, i * 5.0f, 7));
		}
		assertTrue(distinctTints.size() >= 4, "chaotic lower-tank dirt must produce varied patches, got " + distinctTints.size());
	}

	@Test
	void barrelHeatPipelineUsesExactSurfaceDepthMatchWithoutWireframeOverlap() {
		RenderPipeline classic = Sector0WorldRenderer.barrelHeatPipeline(null);
		assertEquals(CompareOp.GREATER_THAN_OR_EQUAL, classic.getDepthStencilState().depthTest());
		assertFalse(classic.getDepthStencilState().writeDepth(), "barrel heat overlay must not write depth");
		assertTrue(classic.getDepthStencilState().depthBiasConstant() > 0.0f,
			"barrel heat overlay must use positive Reverse-Z depth bias to prevent 1-ULP speckle");
		assertTrue(classic.isCull(), "barrel heat overlay must cull backfaces");

		// Must support every MC 26.4 OitStage without returning null (which would crash when OIT is enabled).
		for (OitStage stage : OitStage.values()) {
			RenderPipeline oit = Sector0WorldRenderer.barrelHeatPipeline(stage);
			assertTrue(oit != null, "barrel heat pipeline must support OitStage " + stage);
			assertEquals(CompareOp.GREATER_THAN_OR_EQUAL, oit.getDepthStencilState().depthTest());
			assertFalse(oit.getDepthStencilState().writeDepth());
			assertTrue(oit.getDepthStencilState().depthBiasConstant() > 0.0f);
			assertTrue(oit.isCull());
		}
	}

	@Test
	void headlightsStaySubtleInDaylightAndSoftlyDiffusedAtNight() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			assets.geo(), assets.spec(), RigPose.rest()
		);
		SolidBlockQuery flatGround = (x, y, z) -> y < 64;

		List<LightQuad> dayQuads = HeadlightProjector.project(
			assets.spec().headlights(), hullBones,
			0.0, 64.0, 0.0, new Quaternionf(),
			0.0, 66.0, 4.0, flatGround, 0.0f
		);
		List<LightQuad> nightQuads = HeadlightProjector.project(
			assets.spec().headlights(), hullBones,
			0.0, 64.0, 0.0, new Quaternionf(),
			0.0, 66.0, 4.0, flatGround, 1.0f
		);

		int dayMaxBeamAlpha = maxBeamAlpha(dayQuads);
		int nightMaxBeamAlpha = maxBeamAlpha(nightQuads);
		assertTrue(dayMaxBeamAlpha <= 8,
			"daylight headlight cone must be barely visible, got alpha=" + dayMaxBeamAlpha);
		assertTrue(nightMaxBeamAlpha >= 24 && nightMaxBeamAlpha <= 52,
			"night headlight beam must be softly diffused (not harsh opaque cone), got alpha=" + nightMaxBeamAlpha);
		assertTrue(nightMaxBeamAlpha >= dayMaxBeamAlpha * 4,
			"night headlight cone must be noticeably stronger than daylight");
	}

	@Test
	void headlightsStayPitchStableWithoutDetachedFarOvalAndLensOnlySuppressesRasterBeam() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets assets = registry.get("m1a2_sepv3_abrams");
		Map<String, Matrix4f> hullBones = VehicleRigSolver.solveHullLocalBones(
			assets.geo(), assets.spec(), RigPose.rest()
		);
		SolidBlockQuery flatGround = (x, y, z) -> y < 64;

		// Slight nose-up pitch (+5 deg): must still emit smooth continuous ground quads without flickering out!
		Quaternionf pitchedUp = InterpolationMath.chassisRotationYXZ(0.0f, (float) Math.toRadians(5.0), 0.0f);
		List<LightQuad> pitchedQuads = HeadlightProjector.project(
			assets.spec().headlights(), hullBones,
			0.0, 64.0, 0.0, pitchedUp,
			0.0, 66.0, 4.0, flatGround, 1.0f, false
		);
		boolean hasNearGroundStrip = false;
		for (LightQuad q : pitchedQuads) {
			if (Math.abs(q.y0() - (-1.975f)) < 0.05f && q.z0() > -12.0f) {
				hasNearGroundStrip = true;
			}
		}
		assertTrue(hasNearGroundStrip, "slight nose-up pitch must keep continuous near-hull ground diffusion without blinking");

		// Shader-active lensOnly=true must suppress raster ground/cone quads and keep only compact lamp lens discs.
		List<LightQuad> fullNight = HeadlightProjector.project(
			assets.spec().headlights(), hullBones,
			0.0, 64.0, 0.0, new Quaternionf(),
			0.0, 66.0, 4.0, flatGround, 1.0f, false
		);
		List<LightQuad> lensOnly = HeadlightProjector.project(
			assets.spec().headlights(), hullBones,
			0.0, 64.0, 0.0, new Quaternionf(),
			0.0, 66.0, 4.0, flatGround, 1.0f, true
		);
		assertTrue(!lensOnly.isEmpty() && lensOnly.size() < fullNight.size() / 2,
			"lensOnly mode must suppress raster cones/ground strips (lensOnly=" + lensOnly.size() + ", full=" + fullNight.size() + ")");
		for (LightQuad q : lensOnly) {
			assertTrue(Math.hypot(q.z2() - q.z0(), q.x2() - q.x0()) < 0.6,
				"lensOnly mode must not emit long beam cones or ground pools");
		}

		// Sector0ShaderBridge yields cleanly to FLIR/NVG and tracks pending dynamic lights cleanly.
		assertEquals(
			null,
			com.sector0.client.render.Sector0ShaderBridge.resolveActivePostEffect(null, true, false),
			"Sector0ShaderBridge must yield when FLIR is active"
		);
		assertEquals(
			null,
			com.sector0.client.render.Sector0ShaderBridge.resolveActivePostEffect(null, false, true),
			"Sector0ShaderBridge must yield when NVG is active"
		);
		com.sector0.client.render.Sector0ShaderBridge.beginFrame(
			new Matrix4f(), new Matrix4f(), 1.0f, 0.0f, 0.1f, 0.12f, 0.18f, false
		);
		for (int i = 0; i < 24; i++) {
			com.sector0.client.render.Sector0ShaderBridge.addPointLight(
				i * 2.0, 65.0, -5.0, 0.0, 66.0, 0.0, 10.0f, 1.0f, 0.8f, 0.4f, 0.5f + i * 0.05f
			);
		}
		assertEquals(24, com.sector0.client.render.Sector0ShaderBridge.pendingLightCount());
	}

	@Test
	void ricochetDecalProjectsAlongTrajectoryClampsWithinPlateAndHandlesDegenerateDir() {
		Vector3f faceU = new Vector3f(1.0f, 0.0f, 0.0f);
		Vector3f faceV = new Vector3f(0.0f, 1.0f, 0.0f);

		float diagAng = Sector0WorldRenderer.computeProjectedDecalAngleRad(
			new Vector3f(0.70710678f, 0.70710678f, 0.0f), faceU, faceV, 0.25f
		);
		assertEquals((float) (Math.PI / 4.0), diagAng, 1e-4f, "diagonal trajectory should project to +PI/4");

		float negUAng = Sector0WorldRenderer.computeProjectedDecalAngleRad(
			new Vector3f(-1.0f, 0.0f, 0.0f), faceU, faceV, 0.25f
		);
		assertEquals((float) Math.PI, Math.abs(negUAng), 1e-4f, "-U trajectory should project to PI");

		// Review Focus #3: purely normal, zero, and NaN directions must return finite fallback angle.
		float normalFallback = Sector0WorldRenderer.computeProjectedDecalAngleRad(
			new Vector3f(0.0f, 0.0f, 1.0f), faceU, faceV, 0.75f
		);
		assertEquals(0.75f, normalFallback, 1e-6f);
		float zeroFallback = Sector0WorldRenderer.computeProjectedDecalAngleRad(
			new Vector3f(0.0f, 0.0f, 0.0f), faceU, faceV, -0.5f
		);
		assertEquals(-0.5f, zeroFallback, 1e-6f);
		float nanFallback = Sector0WorldRenderer.computeProjectedDecalAngleRad(
			new Vector3f(Float.NaN, 1.0f, 0.0f), faceU, faceV, 1.1f
		);
		assertEquals(1.1f, nanFallback, 1e-6f);
		assertTrue(Float.isFinite(Sector0WorldRenderer.computeProjectedDecalAngleRad(null, faceU, faceV, Float.NaN)));

		// Rotated AABB clamping must keep corners strictly inside plate bounds while preserving aspect ratio.
		float ang = (float) (Math.PI / 4.0);
		float[] clamped = Sector0WorldRenderer.clampRotatedDecalHalfExtents(0.60f, 0.24f, ang, 0.45f, 0.45f);
		float c = Math.abs((float) Math.cos(ang));
		float s = Math.abs((float) Math.sin(ang));
		assertTrue(c * clamped[0] + s * clamped[1] <= 0.45f + 1e-4f, "rotated U half-extent exceeded plate bound");
		assertTrue(s * clamped[0] + c * clamped[1] <= 0.45f + 1e-4f, "rotated V half-extent exceeded plate bound");
		assertEquals(0.60f / 0.24f, clamped[0] / clamped[1], 1e-3f, "aspect ratio must be preserved when clamping");

		// On a large 3m x 3m plate (availHalf = 1.5m), a faceV-aligned ricochet (PI/2) and 45-deg penetration keep full size.
		float[] vertRic = Sector0WorldRenderer.clampRotatedDecalHalfExtents(0.60f, 0.24f, (float) (Math.PI / 2.0), 1.50f, 1.50f);
		assertEquals(0.60f, vertRic[0], 1e-5f, "faceV-aligned ricochet on large plate must not shrink");
		assertEquals(0.24f, vertRic[1], 1e-5f, "faceV-aligned ricochet width must not shrink");
		float[] diagPen = Sector0WorldRenderer.clampRotatedDecalHalfExtents(0.40f, 0.40f, ang, 0.40f * 1.42f, 0.40f * 1.42f);
		assertEquals(0.40f, diagPen[0], 1e-5f, "45-deg penetration inside 1.42x clearance must not shrink");

		// Safe forward nudge stays full when clearance permits and drops cleanly to 0 near plate edges.
		float fullNudge = Sector0WorldRenderer.computeSafeForwardNudge(0.60f, 0.24f, (float) (Math.PI / 2.0), 1.50f, 1.50f, 0.15f);
		assertEquals(0.09f, fullNudge, 1e-5f, "ample plate clearance should allow full 0.15*halfU lead");
		float edgeNudge = Sector0WorldRenderer.computeSafeForwardNudge(0.40f, 0.16f, (float) (Math.PI / 2.0), 1.50f, 0.40f, 0.15f);
		assertEquals(0.0f, edgeNudge, 1e-6f, "tight plate edge must clamp forward nudge to 0 to prevent overhang");

		// Multi-variant hash across 20 hit positions must span all 3 variants {0, 1, 2}.
		java.util.Set<Integer> seen = new java.util.HashSet<>();
		for (int i = 0; i < 20; i++) {
			int v = Sector0WorldRenderer.computeArmorDecalVariant(new float[] {i * 0.17f - 1.5f, 0.8f + i * 0.09f, -i * 0.23f});
			assertTrue(v >= 0 && v <= 2, "variant out of range: " + v);
			seen.add(v);
		}
		assertEquals(3, seen.size(), "expected all 3 armor decal variants across 20 positions");
	}

	private static int maxBeamAlpha(List<LightQuad> quads) {
		int best = 0;
		for (LightQuad q : quads) {
			// Skip ground pool quads at camRelY ~= -1.975 and tiny lamp lens quads (< 0.4 m long).
			boolean isGroundPool = Math.abs(q.y0() - (-1.975f)) < 0.05f && Math.abs(q.y1() - (-1.975f)) < 0.05f;
			double len = Math.hypot(q.z2() - q.z0(), q.x2() - q.x0());
			if (!isGroundPool && len > 0.6) {
				best = Math.max(best, Math.max((q.c0() >>> 24) & 0xFF, (q.c2() >>> 24) & 0xFF));
			}
		}
		return best;
	}
}

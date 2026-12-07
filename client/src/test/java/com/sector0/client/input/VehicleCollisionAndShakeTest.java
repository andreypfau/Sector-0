package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.input.VehicleCollisionHelper.WorldObb;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpecLoader;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ProjectileSpawn;
import com.sector0.client.protocol.Sector0Messages.VehicleCue;
import com.sector0.client.protocol.Sector0Messages.VehicleCueKind;
import com.sector0.client.protocol.Sector0Messages.VehicleHitDecal;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.VehicleClientEntity;
import java.util.List;
import java.util.Optional;
import java.util.OptionalDouble;
import org.junit.jupiter.api.Test;

class VehicleCollisionAndShakeTest {
	private static final long FRAME_NS = 10_000_000_000L;

	private static ClientWorldState worldWithAbrams(double x, double y, double z, float yawRad) {
		ClientWorldState world = new ClientWorldState();
		world.apply(
			new VehicleSpawn(7, "m1a2_sepv3_abrams", new double[] {x, y, z}, yawRad, 0f, 0f, 0f, 0f, 0f, 0f),
			10_000L,
			FRAME_NS
		);
		return world;
	}

	@Test
	void rayObbBoardingEnforcesSurfaceReachFacingDirectionAndOcclusion() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.0f);
		VehicleClientEntity abrams = world.vehicle(7).orElseThrow();
		VehicleAssets va = assets.get("m1a2_sepv3_abrams");

		// Side hull is at x = +/- 1.80 m. Standing at x = 4.2 m is 2.4 m from hull surface (<= 3.5 m).
		OptionalDouble hit = VehicleCollisionHelper.rayIntersectVehicleObb(
			4.2, 65.6, 0.0,
			-1.0, 0.0, 0.0,
			abrams, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
		);
		assertTrue(hit.isPresent(), "expected ray-OBB hit at 2.4m from hull flank");
		assertTrue(hit.getAsDouble() < 3.0);

		// Standing at x = 6.0 m is 4.2 m from hull surface (> 3.5 m) -> rejected.
		assertTrue(
			VehicleCollisionHelper.rayIntersectVehicleObb(
				6.0, 65.6, 0.0, -1.0, 0.0, 0.0,
				abrams, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
			).isEmpty(),
			"must reject boarding beyond 3.5 m OBB surface distance"
		);

		// Standing 2.0 m from flank but looking away (+X) -> rejected.
		assertTrue(
			VehicleCollisionHelper.rayIntersectVehicleObb(
				3.8, 65.6, 0.0, 1.0, 0.0, 0.0,
				abrams, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
			).isEmpty(),
			"must reject boarding when looking away from vehicle"
		);

		// Standing 0.5 m from flank (inside +0.5 m inflate margin) looking 180 deg away (+X) -> strictly rejected.
		assertTrue(
			VehicleCollisionHelper.rayIntersectVehicleObb(
				2.3, 65.6, 0.0, 1.0, 0.0, 0.0,
				abrams, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
			).isEmpty(),
			"must reject ultra-close back-turned boarding at 0.5 m"
		);

		// Occluded by wall -> findLookTargetVehicle returns empty.
		Optional<VehicleClientEntity> blocked = VehicleCollisionHelper.findLookTargetVehicle(
			4.2, 65.6, 0.0, -1.0, 0.0, 0.0,
			world, assets, FRAME_NS, hitDist -> true
		);
		assertTrue(blocked.isEmpty(), "wall-occluded vehicle must not be enterable");

		// Unoccluded -> returns vehicle 7.
		Optional<VehicleClientEntity> clear = VehicleCollisionHelper.findLookTargetVehicle(
			4.2, 65.6, 0.0, -1.0, 0.0, 0.0,
			world, assets, FRAME_NS, hitDist -> false
		);
		assertEquals(7, clear.orElseThrow().vehicleId());
	}

	@Test
	void cameraAntiClippingDetectsInteriorAndKeepsOpticPositionsClear() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.4f);
		VehicleClientEntity abrams = world.vehicle(7).orElseThrow();
		VehicleAssets va = assets.get("m1a2_sepv3_abrams");
		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(abrams, va, FRAME_NS);

		// Center of hull and center of turret must be flagged as inside vehicle.
		assertTrue(VehicleCollisionHelper.isPointInsideVehicle(0.0, 64.9, 0.0, pose, va.spec(), false, 0.25f));
		assertTrue(VehicleCollisionHelper.isPointInsideVehicle(0.0, 66.0, 0.2, pose, va.spec(), false, 0.25f));

		// Pushing a clipped turret-interior camera out must leave it strictly outside the vehicle OBB.
		double[] pushed = VehicleCollisionHelper.pushPointOutsideVehicle(0.0, 66.0, 0.2, pose, va.spec(), false, 0.25f);
		assertFalse(
			VehicleCollisionHelper.isPointInsideVehicle(pushed[0], pushed[1], pushed[2], pose, va.spec(), false, 0.20f),
			"pushed camera must be outside inflated vehicle OBB"
		);
		assertTrue(pushed[1] > 66.5, "turret pushout should lift cleanly above turret roof, got y=" + pushed[1]);

		// All 3 updated Abrams 1st-person optics must sit outside uninflated hull + armor plates.
		for (OpticDef optic : va.spec().optics()) {
			double[] p = pose.toWorldPoint(optic.parentBone(), optic.pos(), 2.2f);
			assertFalse(
				VehicleCollisionHelper.isPointInsideVehicle(p[0], p[1], p[2], pose, va.spec(), false, 0.0f),
				"optic " + optic.id() + " must sit clear of hull and armor plates, pos=" + p[0] + "," + p[1] + "," + p[2]
			);
		}
	}

	@Test
	void playerCollisionBlocksTankSidesAndSupportsWalkingOnHullAndTurretRoof() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.0f);

		// 1. Walking into the tank side (x = 1.80 m) from x = 2.20 m with player half-width 0.30 m is blocked cleanly.
		double[] sideMove = VehicleCollisionHelper.resolvePlayerMovement(
			1.90, 64.0, -0.30,
			2.50, 65.8, 0.30,
			-0.40, 0.0, 0.0,
			0.6f, true, world, assets, FRAME_NS
		);
		assertTrue(sideMove[0] > -0.15, "player must not walk through hull flank, dx=" + sideMove[0]);

		// 2. Falling onto the rear engine deck (top ~65.70 m) stops on deck instead of falling through hull.
		double[] deckLand = VehicleCollisionHelper.resolvePlayerMovement(
			-0.30, 65.75, 2.70,
			0.30, 67.55, 3.30,
			0.0, -0.25, 0.0,
			0.6f, false, world, assets, FRAME_NS
		);
		assertTrue(deckLand[1] > -0.10, "expected player feet to land on engine deck, dy=" + deckLand[1]);

		// 3. Falling onto the turret roof (top ~66.46 m) stops solidly on turret roof.
		double[] roofLand = VehicleCollisionHelper.resolvePlayerMovement(
			-0.30, 66.52, -0.30,
			0.30, 68.32, 0.30,
			0.0, -0.25, 0.0,
			0.6f, false, world, assets, FRAME_NS
		);
		assertTrue(roofLand[1] > -0.10, "expected player feet to land on turret roof, dy=" + roofLand[1]);

		// 4. Walking from front glacis (y=65.18, ahead of turret cheeks) onto mid-hull (y=65.45, step 0.27 <= 0.6) steps up cleanly.
		double[] stepUp = VehicleCollisionHelper.resolvePlayerMovement(
			-0.30, 65.18, -3.10,
			0.30, 66.98, -2.50,
			0.0, 0.0, 0.30,
			0.6f, true, world, assets, FRAME_NS
		);
		assertTrue(stepUp[1] > 0.20, "expected smooth step-up from glacis onto mid-hull, dy=" + stepUp[1]);
		assertTrue(stepUp[2] > 0.20, "expected forward progress while stepping up, dz=" + stepUp[2]);

		// 5. Survival single-jump (peak ~1.25 m) onto 0.95 m lower fender/track ledge from side ahead of turret, then step-up onto hull.
		double[] fenderLand = VehicleCollisionHelper.resolvePlayerMovement(
			1.66, 65.05, -2.95,
			2.26, 66.85, -2.35,
			0.0, -0.25, 0.0,
			0.6f, false, world, assets, FRAME_NS
		);
		assertTrue(fenderLand[1] > -0.15, "survival jump should land on ~0.95 m fender ledge (y=64.95), dy=" + fenderLand[1]);

		double[] stepFromFender = VehicleCollisionHelper.resolvePlayerMovement(
			1.66, 64.95, -2.95,
			2.26, 66.75, -2.35,
			-0.35, 0.0, 0.0,
			0.6f, true, world, assets, FRAME_NS
		);
		assertTrue(stepFromFender[1] > 0.45, "player on 0.95 m fender ledge should auto-step onto 1.45 m mid-hull, dy=" + stepFromFender[1]);
		assertTrue(stepFromFender[0] < -0.25, "player should advance inward onto hull while stepping up, dx=" + stepFromFender[0]);

		// 6. Rotated tank (yaw = 45 deg) still solidly blocks horizontal penetration.
		ClientWorldState rotatedWorld = worldWithAbrams(0.0, 64.0, 0.0, (float) (Math.PI / 4.0));
		double[] rotPush = VehicleCollisionHelper.resolvePlayerMovement(
			-0.30, 64.0, -0.30,
			0.30, 65.8, 0.30,
			0.0, 0.0, 0.0,
			0.6f, true, rotatedWorld, assets, FRAME_NS
		);
		assertTrue(Math.hypot(rotPush[0], rotPush[2]) > 0.05, "stationary player overlapped by rotated hull must be pushed out");
		assertTrue(Math.hypot(rotPush[0], rotPush[2]) <= 0.56, "pushout must stay bounded per tick");
	}

	@Test
	void springArmBoxCastPreventsSolidWallClippingAtObliquePitchAndOccludesNameTagsBehindTank() {
		// Vertical brick wall occupies z <= -15.0 (blocks at z=-16, face at z=-15.0).
		// Orbit pivot sits at (15.5, -56.5, -13.5), looking at yaw=0, pitch=-20 deg (backDir goes toward -Z and -Y).
		double pitchRad = Math.toRadians(-20.0);
		double backX = 0.0;
		double backY = Math.sin(pitchRad); // -0.342
		double backZ = -Math.cos(pitchRad); // -0.940
		double wallFaceZ = -15.0;

		float safeDist = VehicleCollisionHelper.computeSafeSpringArmDistance(
			15.5, -56.5, -13.5,
			backX, backY, backZ,
			8.5f,
			VehicleCollisionHelper.CAMERA_BOX_MARGIN_M,
			VehicleCollisionHelper.CAMERA_WALL_PULLBACK_M,
			(sx, sy, sz, ex, ey, ez) -> {
				if (sz <= wallFaceZ) {
					return 0.0;
				}
				if (ez < wallFaceZ) {
					double frac = (wallFaceZ - sz) / (ez - sz);
					return frac * Math.sqrt((ex - sx) * (ex - sx) + (ey - sy) * (ey - sy) + (ez - sz) * (ez - sz));
				}
				return Double.NaN;
			}
		);
		double camZ = -13.5 + backZ * safeDist;
		assertTrue(
			camZ >= wallFaceZ + 0.22,
			"padded spring-arm must keep camera eye >= 0.22 m clear of brick wall at z=-15, got camZ=" + camZ
		);

		// Nametag occlusion behind 65-ton Abrams hull.
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.0f);
		// Camera at z = +8, target player standing behind tank at z = -8 (head y = 65.9) -> occluded by hull/turret!
		assertTrue(
			VehicleCollisionHelper.isSegmentOccludedByVehicle(
				0.0, 65.5, 8.0,
				0.0, 65.9, -8.0,
				world, assets, FRAME_NS
			),
			"nametag behind solid Abrams hull must be occluded"
		);
		// Target player standing beside the tank in clear view -> NOT occluded!
		assertFalse(
			VehicleCollisionHelper.isSegmentOccludedByVehicle(
				0.0, 65.5, 8.0,
				6.0, 65.9, 0.0,
				world, assets, FRAME_NS
			),
			"nametag in open line of sight must remain visible"
		);
		// Target player standing on top of the turret roof (head y = 68.4) -> NOT occluded!
		assertFalse(
			VehicleCollisionHelper.isSegmentOccludedByVehicle(
				0.0, 66.5, 8.0,
				0.0, 68.4, 0.0,
				world, assets, FRAME_NS
			),
			"nametag above turret roof must remain visible"
		);
	}

	@Test
	void cameraShakeRespondsToCannonFireHitsExplosionsAndDecaysCleanly() {
		CameraShakeController shake = new CameraShakeController();
		assertEquals(ShakeOffset.ZERO, shake.sample(0.016f));

		// Gunner sight 120mm fire kicks nose upward (negative pitch) and creates stronger trauma than 3rd-person.
		shake.onOwnCannonFire(120.0f, true);
		float gunnerTrauma = shake.trauma();
		ShakeOffset firstFrame = shake.sample(0.016f);
		assertTrue(firstFrame.pitchDeg() < -0.5f, "expected upward pitch kick on 120mm shot, got " + firstFrame.pitchDeg());

		shake.reset();
		assertEquals(0.0f, shake.trauma(), 1e-6f);
		shake.onOwnCannonFire(120.0f, false);
		assertTrue(gunnerTrauma > shake.trauma(), "gunner sight recoil shake should be stronger than 3rd-person");

		// Decays to zero after ~1s.
		for (int i = 0; i < 80; i++) {
			shake.sample(0.02f);
		}
		assertEquals(ShakeOffset.ZERO, shake.sample(0.02f));

		// Penetration hit causes stronger trauma than ricochet.
		shake.onOwnVehicleHit(ImpactKind.RICOCHET);
		float ricochetTrauma = shake.trauma();
		shake.reset();
		shake.onOwnVehicleHit(ImpactKind.PENETRATION);
		assertTrue(shake.trauma() > ricochetTrauma);

		// Nearby explosion attenuates with distance and ignores >= 48 m.
		shake.reset();
		shake.onNearbyExplosion(60.0, 1.0f);
		assertEquals(0.0f, shake.trauma(), 1e-6f);
		shake.onNearbyExplosion(10.0, 0.8f);
		assertTrue(shake.trauma() > 0.4f);

		// Hard bump ignores small deltas <= 2.2 m/s and triggers above.
		shake.reset();
		shake.onHardBump(1.5f);
		assertEquals(0.0f, shake.trauma(), 1e-6f);
		shake.onHardBump(4.5f);
		assertTrue(shake.trauma() > 0.15f);
	}

	@Test
	void walkingIntoTurretFromMidHullDeckProducesZeroVerticalBounce() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.0f);

		// 1. Standing on mid-hull deck (y = 65.45) beside right turret cheek and walking straight into it for 20 ticks.
		var va = assets.get("m1a2_sepv3_abrams");
		var veh = world.vehicles().iterator().next();
		var pose = com.sector0.client.render.Sector0WorldRenderer.interpolatePoseNs(veh, va, FRAME_NS);
		var turretObb = VehicleCollisionHelper.buildTurretEnvelopeObb(pose, va.spec(), false).orElseThrow();
		double turretMaxX = turretObb.cx() + turretObb.hx();

		double cx = turretMaxX + 0.32;
		double minY = 64.0 + (2.0 * (12.0 / 16.0) + 0.15) * 0.88;
		double cz = 0.0;
		for (int tick = 0; tick < 20; tick++) {
			double[] move = VehicleCollisionHelper.resolvePlayerMovement(
				cx - 0.30, minY, cz - 0.30,
				cx + 0.30, minY + 1.80, cz + 0.30,
				-0.15, -0.0784, 0.0,
				0.6f, true, world, assets, FRAME_NS
			);
			assertTrue(Math.abs(move[1]) < 1e-4, "expected zero vertical bounce at tick " + tick + ", dy=" + move[1]);
			cx += move[0];
			minY += move[1];
			cz += move[2];
			assertTrue(cx - 0.30 >= turretMaxX - 0.005, "player must not penetrate turret cheek at tick " + tick + ", minX=" + (cx - 0.30) + " turretMaxX=" + turretMaxX);
		}
		assertEquals(64.0 + (2.0 * (12.0 / 16.0) + 0.15) * 0.88, minY, 1e-4);

		// 2. Walking forward along turret cheek starting near rear-deck seam (z = 1.85) while pressing into turret: zero seam bounce.
		cx = turretMaxX + 0.32;
		minY = 64.0 + (2.0 * (12.0 / 16.0) + 0.15) * 0.88;
		cz = 1.85;
		for (int tick = 0; tick < 20; tick++) {
			double[] move = VehicleCollisionHelper.resolvePlayerMovement(
				cx - 0.30, minY, cz - 0.30,
				cx + 0.30, minY + 1.80, cz + 0.30,
				-0.10, -0.0784, -0.08,
				0.6f, true, world, assets, FRAME_NS
			);
			assertTrue(Math.abs(move[1]) < 1e-4, "expected zero vertical seam bounce at tick " + tick + ", dy=" + move[1]);
			cx += move[0];
			minY += move[1];
			cz += move[2];
			assertTrue(cx - 0.30 >= turretMaxX - 0.005, "player must slide cleanly outside turret cheek at tick " + tick + ", minX=" + (cx - 0.30));
		}
		assertEquals(64.0 + (2.0 * (12.0 / 16.0) + 0.15) * 0.88, minY, 1e-4);
		assertTrue(cz < 0.5, "player should slide smoothly forward along the turret side, final z=" + cz);
	}

	@Test
	void coaxMgFireAndBulletImpactsStaySubtleWithoutExplosionShake() {
		CameraShakeController shake = new CameraShakeController();

		// Continuous 7.62mm Coax MG burst stays subtle (trauma <= 0.09, zero pitch kick).
		for (int i = 0; i < 40; i++) {
			shake.onOwnCannonFire(7.62f, true);
		}
		assertTrue(shake.trauma() <= 0.09f + 1e-6f, "7.62mm coax trauma must stay subtle, got " + shake.trauma());
		ShakeOffset coaxOffset = shake.sample(0.016f);
		assertTrue(Math.abs(coaxOffset.pitchDeg()) < 0.05f, "7.62mm coax must not pitch-kick camera, got " + coaxOffset.pitchDeg());

		// Continuous 12.7mm CROWS burst also stays subtle (trauma <= 0.09).
		shake.reset();
		for (int i = 0; i < 40; i++) {
			shake.onOwnCannonFire(12.7f, true);
		}
		assertTrue(shake.trauma() <= 0.09f + 1e-6f, "12.7mm CROWS trauma must stay <= 0.09, got " + shake.trauma());

		// Nearby bullet hits (NON_PENETRATION / RICOCHET / PENETRATION) must NEVER trigger explosion shake.
		shake.reset();
		shake.onNearbyImpact(8.0, ImpactKind.NON_PENETRATION);
		shake.onNearbyImpact(8.0, ImpactKind.RICOCHET);
		shake.onNearbyImpact(8.0, ImpactKind.PENETRATION);
		assertEquals(0.0f, shake.trauma(), 1e-6f, "bullet impacts must not trigger nearby explosion shake");

		// Explosive impacts (TERRAIN_BLAST / BLOWOUT / TURRET_TOSS) still trigger nearby blast shake.
		shake.onNearbyImpact(10.0, ImpactKind.TERRAIN_BLAST);
		assertTrue(shake.trauma() > 0.30f, "terrain blast should still shake nearby vehicles, got " + shake.trauma());

		// Inertial camera tilt: forward accel tilts back (-pitch), sudden braking nods forward (+pitch),
		// lateral acceleration rolls gently, and hard landing dips downward then settles back to zero.
		shake.reset();
		shake.updateVehicleMotion(6.0f, 4.0f, 0.0f, 0.0f, false);
		ShakeOffset accelFrame = shake.sample(0.05f);
		assertTrue(accelFrame.pitchDeg() < -0.1f, "forward accel should tilt camera gently up (-pitch), got " + accelFrame.pitchDeg());
		assertTrue(accelFrame.rollDeg() > 0.05f, "rightward lateral accel should roll camera gently, got " + accelFrame.rollDeg());

		shake.reset();
		shake.updateVehicleMotion(-8.0f, 0.0f, 0.0f, 0.0f, false);
		ShakeOffset brakeFrame = shake.sample(0.05f);
		assertTrue(brakeFrame.pitchDeg() > 0.15f, "hard braking should nod camera forward (+pitch), got " + brakeFrame.pitchDeg());

		shake.reset();
		shake.updateVehicleMotion(0.0f, 0.0f, 0.0f, 5.0f, false);
		ShakeOffset landFrame = shake.sample(0.04f);
		assertTrue(landFrame.pitchDeg() > 0.20f, "landing compression should dip camera downward (+pitch), got " + landFrame.pitchDeg());
		for (int i = 0; i < 80; i++) {
			shake.sample(0.05f);
		}
		assertEquals(ShakeOffset.ZERO, shake.sample(0.05f), "inertial tilt must damp back to exact zero at rest");
	}

	@Test
	void dynamicDeckHeightsAndContinuousLongBarrelObbMatchMultiTankGeometry() throws Exception {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets abrams = assets.get("m1a2_sepv3_abrams");

		// Low-hull Soviet-profile hull (hy = 8.8 u -> hullBaseTop = 1.25 m) + long L/55A1 barrel (muzzle z = -140 u).
		String lowLongJson;
		try (var in = VehicleAssetRegistry.class.getResourceAsStream(
			"/assets/sector0/vehicles/m1a2_sepv3_abrams/m1a2_sepv3_abrams.sector0.json"
		)) {
			lowLongJson = new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8)
				.replace("\"id\": \"m1a2_sepv3_abrams\"", "\"id\": \"low_long_test\"")
				.replace("[28.8, 12.0, 63.0]", "[26.0, 8.8, 56.0]")
				.replace("[0.0, 32.8, -92.92]", "[0.0, 32.8, -140.0]");
		}
		VehicleSpec lowLongSpec = VehicleSpecLoader.parse(lowLongJson);
		VehicleAssets lowLongAssets = new VehicleAssets(
			lowLongSpec, abrams.geo(), abrams.leftLinkQuads(), abrams.rightLinkQuads(), abrams.textureId()
		);
		ClientWorldState world = new ClientWorldState();
		world.apply(
			new VehicleSpawn(11, "low_long_test", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			10_000L, FRAME_NS
		);
		VehicleClientEntity veh = world.vehicle(11).orElseThrow();
		InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, lowLongAssets, FRAME_NS);

		List<WorldObb> obbs = VehicleCollisionHelper.buildSolidCollisionObbs(pose, lowLongSpec, lowLongAssets.geo(), false);
		assertTrue(obbs.size() >= 6, "expected 4 hull deck OBBs + turret + barrel");

		// Rear engine deck OBB (index 3) must scale proportionally to hullBaseTop = 2*(8.8/16)+0.15 = 1.25 m -> 1.275 m,
		// NOT stay stuck at the old hardcoded 1.68 m Abrams constant.
		float hullBaseTop = 2.0f * (8.8f / 16.0f) + 0.15f;
		WorldObb frontObb = obbs.get(1);
		WorldObb midObb = obbs.get(2);
		WorldObb rearObb = obbs.get(3);
		assertEquals(64.0 + hullBaseTop * 0.72, frontObb.topSurfaceYAt(0.0, -2.5), 0.02);
		assertEquals(64.0 + hullBaseTop * 0.88, midObb.topSurfaceYAt(0.0, 0.0), 0.02);
		assertEquals(64.0 + hullBaseTop * 1.02, rearObb.topSurfaceYAt(0.0, 2.5), 0.02);
		assertTrue(rearObb.topSurfaceYAt(0.0, 2.5) < 65.40, "low-hull rear deck must stay well below 65.68 m");

		// Long barrel OBB (last OBB) must span continuously from barrel bone pivot all the way to muzzle (-140 u),
		// with zero gap near the mantlet (length > 6.5 m instead of being capped at 60 u = 3.75 m).
		WorldObb barrelObb = obbs.getLast();
		float barrelLengthM = barrelObb.hz() * 2.0f;
		assertTrue(barrelLengthM > 6.5f, "long L/55A1 barrel OBB must span from barrel pivot to muzzle, got len=" + barrelLengthM);
	}

	@Test
	void vehicleEntityStoresBoundedHitDecalsAndDecaysOpticAndCueEffects() {
		ClientWorldState world = worldWithAbrams(0.0, 64.0, 0.0, 0.0f);
		VehicleClientEntity abrams = world.vehicle(7).orElseThrow();

		// Ring buffer caps at 24 hit decals and evicts oldest cleanly.
		for (int i = 0; i < 30; i++) {
			world.apply(new VehicleHitDecal(
				7,
				"turret",
				new float[] {0.0f, 34.0f, -20.0f - i},
				new float[] {0.0f, 0.0f, -1.0f},
				120.0f,
				i % 2 == 0 ? ImpactKind.PENETRATION : ImpactKind.RICOCHET
			), 10_000L + i * 100L, FRAME_NS + i * 100_000_000L);
		}
		assertEquals(VehicleClientEntity.MAX_HIT_DECALS, abrams.hitDecals().size());
		assertEquals(-26.0f, abrams.hitDecals().getFirst().decal().localPos()[2], 1e-4f, "oldest 6 decals must be evicted");
		assertEquals(-49.0f, abrams.hitDecals().getLast().decal().localPos()[2], 1e-4f);

		// 120mm cannon shot triggers 1st-person optic smoke veil and recoil kick.
		world.apply(new ProjectileSpawn(
			1, 7, "m829a4",
			new double[] {0.0, 66.0, -7.0}, new float[] {0.0f, 0.0f, -1680.0f}, 120.0f
		), 15_000L, FRAME_NS + 5_000_000_000L);
		assertTrue(abrams.opticSmokeVeilSec() >= 0.70f, "main cannon fire must arm optic smoke veil");
		assertTrue(abrams.opticRecoilKickRad() >= 0.02f, "main cannon fire must arm optic recoil kick");

		// VehicleCue updates transient shake/concussion state and queues for VFX/audio consumers.
		world.apply(new VehicleCue(7, VehicleCueKind.BARREL_BLOCK_THUD, Optional.empty(), new double[] {0, 66, -7}, 0.8f), 15_100L);
		world.apply(new VehicleCue(7, VehicleCueKind.CONCUSSION_NON_PEN, Optional.empty(), new double[] {0, 65, 0}, 0.9f), 15_150L);
		assertTrue(abrams.barrelThudShake() > 0.5f);
		assertTrue(abrams.concussionAlpha() > 0.5f);
		assertEquals(2, world.drainPendingCueEvents().size());
		assertTrue(world.drainPendingCueEvents().isEmpty());

		// Ticking decays all transient timers smoothly to zero.
		for (int i = 0; i < 60; i++) {
			world.tick(0.05f);
		}
		assertEquals(0.0f, abrams.opticSmokeVeilSec(), 1e-4f);
		assertTrue(abrams.opticRecoilKickRad() < 1e-3f);
		assertEquals(0.0f, abrams.barrelThudShake(), 1e-4f);
		assertEquals(0.0f, abrams.concussionAlpha(), 1e-4f);
	}

	@Test
	void wheeledVehiclesComputeCollisionObbsBoardingAndPointChecksWithoutNpe() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();

		for (String specId : List.of("bm21_grad", "m142_himars")) {
			VehicleAssets va = assets.get(specId);
			assertTrue(va.spec().tracksLeft() == null && va.spec().tracksRight() == null, specId + " must be trackless");
			assertTrue(va.spec().isWheeled() && va.spec().wheeled() != null, specId + " must be wheeled");

			ClientWorldState world = new ClientWorldState();
			world.apply(
				new VehicleSpawn(21, specId, new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
				10_000L, FRAME_NS
			);
			VehicleClientEntity veh = world.vehicle(21).orElseThrow();
			InterpolatedVehiclePose pose = Sector0WorldRenderer.interpolatePoseNs(veh, va, FRAME_NS);

			WorldObb boarding = VehicleCollisionHelper.buildBoardingHullObb(pose, va.spec());
			WorldObb chassis = VehicleCollisionHelper.buildChassisHullObb(pose, va.spec());
			assertTrue(boarding.hx() >= 1.2f && boarding.hz() >= 3.4f, specId + " boarding OBB extents: " + boarding);
			assertTrue(chassis.hx() >= 1.2f && chassis.hz() >= 3.4f, specId + " chassis OBB extents: " + chassis);

			// Turret envelope OBB must tightly wrap ONLY the rear rocket launcher pod, NOT the front cab/chassis.
			WorldObb turretObb = VehicleCollisionHelper.buildTurretEnvelopeObb(pose, va.spec(), false).orElseThrow();
			assertTrue(turretObb.cz() > 0.5, specId + " launcher OBB must sit at rear (+Z), got cz=" + turretObb.cz());
			assertFalse(
				turretObb.containsPoint(0.0, 66.0, -2.0, 0.0f),
				specId + " turret envelope OBB must not swallow front cab/hood"
			);

			List<WorldObb> solid = VehicleCollisionHelper.buildSolidCollisionObbs(pose, va.spec(), va.geo(), false);
			assertTrue(solid.size() >= 6, specId + " expected hull + cab/superstructure + launcher OBBs, got " + solid.size());

			// Chassis center, front wheel, and cab interior are inside vehicle; far point is outside.
			assertTrue(VehicleCollisionHelper.isPointInsideVehicle(0.0, 65.0, 0.0, pose, va.spec(), false, 0.0f));
			assertTrue(VehicleCollisionHelper.isPointInsideVehicle(0.0, 66.0, -1.6, pose, va.spec(), false, 0.0f));
			assertTrue(VehicleCollisionHelper.isPointInsideVehicle(-1.0, 64.1, -2.2, pose, va.spec(), false, 0.0f));
			assertFalse(VehicleCollisionHelper.isPointInsideVehicle(5.0, 65.0, 0.0, pose, va.spec(), false, 0.0f));

			double[] pushed = VehicleCollisionHelper.pushPointOutsideVehicle(0.0, 65.0, 0.0, pose, va.spec(), false, 0.2f);
			assertFalse(
				VehicleCollisionHelper.isPointInsideVehicle(pushed[0], pushed[1], pushed[2], pose, va.spec(), false, 0.15f),
				specId + " pushed point must be outside inflated vehicle OBB"
			);

			// Boarding ray from flank at x = 3.2 m (2.0 m from truck flank <= 3.5 m) succeeds; x = 6.0 m fails.
			OptionalDouble hit = VehicleCollisionHelper.rayIntersectVehicleObb(
				3.2, 65.5, 0.0, -1.0, 0.0, 0.0,
				veh, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
			);
			assertTrue(hit.isPresent(), specId + " expected flank boarding hit");
			assertTrue(
				VehicleCollisionHelper.rayIntersectVehicleObb(
					6.0, 65.5, 0.0, -1.0, 0.0, 0.0,
					veh, va, FRAME_NS, VehicleCollisionHelper.ENTER_SURFACE_REACH_M
				).isEmpty(),
				specId + " must reject out-of-reach boarding"
			);

			// Cab door interaction strictly enforces tight proximity (<= 2.0 m) to the actual cab door panel:
			// right beside door_left hits, while standing far away (3.5 m) or beside rear rocket pod is rejected!
			double doorZ = "m142_himars".equals(specId) ? -2.6 : -1.4;
			assertTrue(
				VehicleCollisionHelper.findLookTargetVehicle(
					-2.3, 65.6, doorZ, 1.0, 0.0, 0.0, world, assets, FRAME_NS, null
				).isPresent(),
				specId + " standing directly beside cab door_left must target vehicle"
			);
			assertTrue(
				VehicleCollisionHelper.findLookTargetVehicle(
					-4.5, 65.6, doorZ, 1.0, 0.0, 0.0, world, assets, FRAME_NS, null
				).isEmpty(),
				specId + " standing far from cab door must be rejected"
			);
			assertTrue(
				VehicleCollisionHelper.findLookTargetVehicle(
					-2.3, 65.6, 2.2, 1.0, 0.0, 0.0, world, assets, FRAME_NS, null
				).isEmpty(),
				specId + " standing beside rear rocket pod must NOT allow opening cab door or boarding"
			);

			// Solid side collision blocks walking into wheeled flank.
			double[] sideMove = VehicleCollisionHelper.resolvePlayerMovement(
				1.35, 64.0, -0.30,
				1.95, 65.8, 0.30,
				-0.40, 0.0, 0.0,
				0.6f, true, world, assets, FRAME_NS
			);
			assertTrue(sideMove[0] > -0.25, specId + " player must not walk through wheeled flank, dx=" + sideMove[0]);
		}

		// Tracked SPG Msta-S rear spade must NOT pollute turret envelope OBB.
		VehicleAssets msta = assets.get("msta_s_2s19m2");
		ClientWorldState mstaWorld = new ClientWorldState();
		mstaWorld.apply(
			new VehicleSpawn(22, "msta_s_2s19m2", new double[] {0.0, 64.0, 0.0}, 0f, 0f, 0f, 0f, 0f, 0f, 0f),
			10_000L, FRAME_NS
		);
		InterpolatedVehiclePose mstaPose = Sector0WorldRenderer.interpolatePoseNs(
			mstaWorld.vehicle(22).orElseThrow(), msta, FRAME_NS
		);
		WorldObb mstaTurret = VehicleCollisionHelper.buildTurretEnvelopeObb(mstaPose, msta.spec(), false).orElseThrow();
		assertTrue(
			mstaTurret.cy() - mstaTurret.hy() > 65.2,
			"Msta-S turret OBB bottom must stay above hull deck (not pulled down by spade_rear), bot="
				+ (mstaTurret.cy() - mstaTurret.hy())
		);
	}

	@Test
	void blastKickHasCrispUnderdampedReboundAndEnclosedHullThumpPreservesQuarterTrauma() {
		// 1) Underdamped spring blast kick reverses sign cleanly across u in [0.05, 0.75] and settles to ZERO.
		CameraShakeController rebound = new CameraShakeController();
		rebound.onBlastWaveArrival(22.0f, 18.0f, new float[] {-1.0f, 0.0f, 0.0f}, 0.0f, false, 0);
		float peakFov = rebound.sampleFovKickDeg(false);
		assertTrue(peakFov > 0.5f && peakFov <= 3.5f + 1e-5f, "expected FOV punch in (0.5, 3.5], got " + peakFov);

		float initialRoll = rebound.sample(0.01f).rollDeg();
		assertTrue(Math.abs(initialRoll) > 0.5f, "expected strong initial directional roll snap, got " + initialRoll);
		float maxOppositeRebound = 0.0f;
		for (int i = 0; i < 20; i++) {
			float r = rebound.sample(0.018f).rollDeg();
			if (Math.signum(r) == -Math.signum(initialRoll)) {
				maxOppositeRebound = Math.max(maxOppositeRebound, Math.abs(r));
			}
		}
		assertTrue(maxOppositeRebound > 0.12f,
			"blast kick must exhibit tactile sign-reversing rebound (> 0.12 deg), got " + maxOppositeRebound);
		// After > 0.25 s total, FOV punch must decay cleanly to exact 0.0.
		assertEquals(0.0f, rebound.sampleFovKickDeg(false), 1e-6f, "FOV kick must decay to 0 after 0.25 s");
		for (int i = 0; i < 100; i++) {
			rebound.sample(0.05f);
		}
		assertEquals(ShakeOffset.ZERO, rebound.sample(0.05f), "blast shake must settle to exact ZERO");

		// 2) Enclosed tank 20 m from 11.3 kg blast: exact 0.25x trauma ratio AND noticeable >= 0.45 deg mechanical hull kick.
		CameraShakeController exposed = new CameraShakeController();
		CameraShakeController enclosed = new CameraShakeController();
		float p20 = com.sector0.client.vfx.BlastWaveScheduler.computeOverpressureKpa(
			20.0, 11.3f, new float[] {0f, 1f, 0f}, 0.0f, 0, new float[] {-1f, 0f, 0f}
		);
		exposed.onBlastWaveArrival(p20, 20.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, 0);
		enclosed.onBlastWaveArrival(p20, 20.0f, new float[] {-1f, 0f, 0f}, 0.0f, true, 0);
		assertEquals(exposed.trauma() * 0.25f, enclosed.trauma(), 1e-5f,
			"enclosed armor must preserve exact 0.25x trauma ratio");
		ShakeOffset encKick = enclosed.sample(0.0f);
		float encKickMag = Math.abs(encKick.rollDeg()) + Math.abs(encKick.pitchDeg());
		assertTrue(encKickMag >= 0.45f,
			"enclosed tank hull thump must be >= 0.45 deg at 20m from 155mm blast, got " + encKickMag);

		// 2b) 122mm BM-21 Grad (6.4 kg TNT) at 35 m still delivers tactile enclosed hull kick + seismic shock.
		CameraShakeController gradExposed = new CameraShakeController();
		CameraShakeController gradEnclosed = new CameraShakeController();
		float pGrad35 = com.sector0.client.vfx.BlastWaveScheduler.computeOverpressureKpa(
			35.0, 6.4f, new float[] {0f, 1f, 0f}, 0.0f, 0, new float[] {-1f, 0f, 0f}
		);
		gradExposed.onBlastWaveArrival(pGrad35, 35.0f, new float[] {-1f, 0f, 0f}, 0.0f, false, 0);
		gradEnclosed.onBlastWaveArrival(pGrad35, 35.0f, new float[] {-1f, 0f, 0f}, 0.0f, true, 0);
		assertEquals(gradExposed.trauma() * 0.25f, gradEnclosed.trauma(), 1e-5f,
			"Grad enclosed blast must preserve exact 0.25x trauma ratio");
		ShakeOffset gradKick = gradEnclosed.sample(0.0f);
		float gradKickMag = Math.abs(gradKick.rollDeg()) + Math.abs(gradKick.pitchDeg());
		assertTrue(gradKickMag >= 0.50f,
			"Grad 122mm at 35m must deliver >= 0.50 deg enclosed hull kick, got " + gradKickMag);
		gradEnclosed.reset();
		gradEnclosed.onSeismicGroundShock(6.4f, 35.0f, true);
		ShakeOffset gradSeismic = gradEnclosed.sample(0.01f);
		assertTrue(Math.abs(gradSeismic.pitchDeg()) >= 0.25f,
			"Grad 122mm at 35m must deliver >= 0.25 deg enclosed seismic ground thump, got " + gradSeismic.pitchDeg());

		// 3) 1P optics attenuates external blast + seismic angular shake by 0.65x while preserving own gun recoil.
		CameraShakeController extShake = new CameraShakeController();
		CameraShakeController opticShake = new CameraShakeController();
		extShake.onBlastWaveArrival(p20, 20.0f, new float[] {-1f, 0f, 0f}, 0.0f, true, 0);
		opticShake.onBlastWaveArrival(p20, 20.0f, new float[] {-1f, 0f, 0f}, 0.0f, true, 0);
		extShake.onSeismicGroundShock(11.3f, 20.0f, true);
		opticShake.onSeismicGroundShock(11.3f, 20.0f, true);
		ShakeOffset extOff = extShake.sampleWithSway(0.01f, 0.0f, 1.0f, false);
		ShakeOffset opticOff = opticShake.sampleWithSway(0.01f, 0.0f, 1.0f, true);
		assertEquals(extOff.rollDeg() * 0.65f, opticOff.rollDeg(), 1e-4f,
			"1P optics must attenuate blast+seismic roll by 0.65x");
		assertEquals(extOff.pitchDeg() * 0.65f, opticOff.pitchDeg(), 1e-4f,
			"1P optics must attenuate blast+seismic pitch by 0.65x");
	}
}

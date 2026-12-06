package com.sector0.client.input;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.input.CameraShakeController.ShakeOffset;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.VehicleSpawn;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.render.Sector0WorldRenderer.InterpolatedVehiclePose;
import com.sector0.client.state.ClientWorldState;
import com.sector0.client.state.VehicleClientEntity;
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

		// 5. Rotated tank (yaw = 45 deg) still solidly blocks horizontal penetration.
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
}

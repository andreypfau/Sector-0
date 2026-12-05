package com.sector0.client.hud;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.hud.XRayProjection.DamageTier;
import com.sector0.client.hud.XRayProjection.ProjectedModule;
import com.sector0.client.hud.XRayProjection.ProjectedSegment;
import com.sector0.client.hud.XRayProjection.ProjectedXRay;
import com.sector0.client.input.BallisticReticleMath;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.protocol.Sector0Messages.ImpactKind;
import com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta;
import com.sector0.client.protocol.Sector0Messages.SpallRay;
import com.sector0.client.protocol.Sector0Messages.XRayHit;
import java.util.List;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;

class XRayProjectionTest {

	@Test
	void computesBallisticDropForLrfRangeAndValidatesXRayProjection() {
		float drop = BallisticReticleMath.ballisticDropMeters(1000.0f, 1680.0f, 0.00018f);
		assertTrue(
			drop >= 1.6f && drop <= 2.2f,
			"Expected M829A4 1000m drop in [1.6, 2.2] m, got " + drop
		);
		assertEquals(0.0f, BallisticReticleMath.ballisticDropMeters(Float.NaN, 1680.0f, 0.00018f), 1e-6f);
		assertEquals(0.0f, BallisticReticleMath.ballisticDropMeters(1000.0f, 0.0f, 0.00018f), 1e-6f);
		float dropPx1x = BallisticReticleMath.dropPixels(1000.0f, 1680.0f, 0.00018f, 70.0f, 720);
		float dropPx10x = BallisticReticleMath.dropPixels(1000.0f, 1680.0f, 0.00018f, 7.0f, 720);
		assertTrue(dropPx1x > 0.5f && dropPx10x > dropPx1x * 9.0f, "Expected dropPixels to scale with zoom");

		Matrix4f viewProj = new Matrix4f().perspective((float) Math.toRadians(70.0), 16.0f / 9.0f, 0.05f, 1000.0f);
		Optional<float[]> center = BallisticReticleMath.projectWorldToScreen(
			new Vector3f(0.0f, 0.0f, -100.0f), viewProj, 640, 360
		);
		assertTrue(center.isPresent());
		assertEquals(320.0f, center.get()[0], 1e-3f);
		assertEquals(180.0f, center.get()[1], 1e-3f);
		assertTrue(
			BallisticReticleMath.projectWorldToScreen(new Vector3f(0.0f, 0.0f, 10.0f), viewProj, 640, 360).isEmpty()
		);

		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		XRayHit hit = new XRayHit(
			7,
			"m1a2_sepv3_abrams",
			"m829a4",
			ImpactKind.PENETRATION,
			0.35f,
			0.05f,
			new float[] {0.1f, 2.0f, -1.8f},
			List.of(
				new float[] {0.1f, 2.0f, -1.8f},
				new float[] {0.1f, 1.95f, -0.9f},
				new float[] {0.1f, 1.9f, 0.4f}
			),
			List.of(
				new SpallRay(new float[] {0.1f, 1.95f, -0.9f}, new float[] {-0.4f, 1.85f, 0.2f}),
				new SpallRay(new float[] {0.1f, 1.95f, -0.9f}, new float[] {0.5f, 2.1f, 0.5f})
			),
			List.of(
				new ModuleDamageDelta("breech", 0.0f, 180.0f, true),
				new ModuleDamageDelta("gunner", 25.0f, 100.0f, false),
				new ModuleDamageDelta("turret_drive", 55.0f, 110.0f, false),
				new ModuleDamageDelta("engine", 220.0f, 260.0f, false)
			),
			480.0f,
			700.0f,
			false
		);

		int w = XRayProjection.DEFAULT_WIDTH;
		int h = XRayProjection.DEFAULT_HEIGHT;
		assertEquals(140, w);
		assertEquals(100, h);

		Optional<ProjectedXRay> projectedOpt = XRayProjection.project(
			hit, abrams.spec(), abrams.geo(), w, h, 1.0f
		);
		assertTrue(projectedOpt.isPresent());
		ProjectedXRay projected = projectedOpt.get();
		assertEquals(1.0f, projected.alpha(), 1e-4f);
		assertFalse(projected.modules().isEmpty());
		assertFalse(projected.turretOutline().isEmpty());
		assertEquals(3, projected.pathPoints().size());
		assertEquals(2, projected.spallRays().size());

		assertInBounds(projected.entryPoint()[0], projected.entryPoint()[1], w, h);
		for (float[] pt : projected.pathPoints()) {
			assertInBounds(pt[0], pt[1], w, h);
		}
		for (ProjectedSegment seg : projected.spallRays()) {
			assertInBounds(seg.x0(), seg.y0(), w, h);
			assertInBounds(seg.x1(), seg.y1(), w, h);
		}
		for (ProjectedModule mod : projected.modules()) {
			assertInBounds(mod.centerX() - mod.halfW(), mod.centerY() - mod.halfH(), w, h);
			assertInBounds(mod.centerX() + mod.halfW(), mod.centerY() + mod.halfH(), w, h);
		}

		// Verify 4 damage color tiers: green > 0.7, yellow > 0.35, orange > 0.0, destroyed <= 0.0.
		assertEquals(DamageTier.HEALTHY, XRayProjection.classifyDamage(0.85f, false));
		assertEquals(DamageTier.LIGHT_DAMAGE, XRayProjection.classifyDamage(0.50f, false));
		assertEquals(DamageTier.HEAVY_DAMAGE, XRayProjection.classifyDamage(0.25f, false));
		assertEquals(DamageTier.DESTROYED, XRayProjection.classifyDamage(0.0f, true));
		int green = XRayProjection.moduleColorArgb(0.85f, false);
		int yellow = XRayProjection.moduleColorArgb(0.50f, false);
		int orange = XRayProjection.moduleColorArgb(0.25f, false);
		int destroyed = XRayProjection.moduleColorArgb(0.0f, true);
		assertNotEquals(green, yellow);
		assertNotEquals(yellow, orange);
		assertNotEquals(orange, destroyed);

		// Verify display fade & expiry at >= 5.5 s.
		Optional<ProjectedXRay> fading = XRayProjection.project(
			hit, abrams.spec(), abrams.geo(), w, h, 5.0f
		);
		assertTrue(fading.isPresent());
		assertTrue(fading.get().alpha() > 0.0f && fading.get().alpha() < 1.0f);

		assertTrue(XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 5.5f).isEmpty());
		assertTrue(XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 6.0f).isEmpty());
	}

	private static void assertInBounds(float x, float y, int w, int h) {
		assertTrue(x >= 0.0f && x <= w, "x out of [0.." + w + "]: " + x);
		assertTrue(y >= 0.0f && y <= h, "y out of [0.." + h + "]: " + y);
	}
}

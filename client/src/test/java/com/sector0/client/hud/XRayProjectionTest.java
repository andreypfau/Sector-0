package com.sector0.client.hud;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.hud.HudIconAtlas.MiniIcon;
import com.sector0.client.hud.XRayProjection.DamageTier;
import com.sector0.client.hud.XRayProjection.HitcamDamageSummary;
import com.sector0.client.hud.XRayProjection.ModuleCallout;
import com.sector0.client.hud.XRayProjection.ProjectedModule;
import com.sector0.client.hud.XRayProjection.ProjectedSegment;
import com.sector0.client.hud.XRayProjection.ProjectedXRay;
import com.sector0.client.hud.XRayProjection.VerdictKind;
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
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class XRayProjectionTest {

	@Test
	void computesBallisticDropForLrfRangeAndValidatesXRayProjectionTimeline() {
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
			false,
			Optional.empty(),
			false
		);

		int w = XRayProjection.DEFAULT_WIDTH;
		int h = XRayProjection.DEFAULT_HEIGHT;
		assertEquals(164, w);
		assertEquals(74, h);

		XRayProjection.clearCacheForTests();

		// Phase 1 (0.10 s): incoming shell streaking, spall not yet expanded, modules not yet lit up.
		ProjectedXRay phase1 = XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 0.10f).orElseThrow();
		assertEquals(1L, XRayProjection.cacheMissCount(), "first frame should populate static cutaway cache");
		assertEquals(0L, XRayProjection.cacheHitCount());
		assertEquals(1.0f, phase1.alpha(), 1e-4f);
		assertTrue(phase1.shellProgress() > 0.2f && phase1.shellProgress() < 0.9f);
		assertEquals(0.0f, phase1.spallProgress(), 1e-4f);
		assertTrue(phase1.spallRays().isEmpty(), "Spall cone should not appear before 0.22 s");
		assertEquals(0.0f, phase1.moduleRevealProgress(), 1e-4f);
		assertInBounds(phase1.incomingStart()[0], phase1.incomingStart()[1], w, h);

		// Entry flash peaks right around 0.20 s (reuses static cache with zero bone solving!).
		ProjectedXRay impactFlash = XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 0.20f).orElseThrow();
		assertTrue(impactFlash.entryFlashAlpha() > 0.8f, "Expected bright entry flash around 0.20 s");
		assertEquals(1L, XRayProjection.cacheMissCount());
		assertEquals(1L, XRayProjection.cacheHitCount());

		// Phase 2 (0.40 s): spall cone actively expanding and modules sequentially lighting up.
		ProjectedXRay phase2 = XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 0.40f).orElseThrow();
		assertEquals(1.0f, phase2.shellProgress(), 1e-4f);
		assertTrue(phase2.spallProgress() > 0.2f && phase2.spallProgress() < 0.8f);
		assertEquals(2, phase2.spallRays().size());
		assertTrue(phase2.moduleRevealProgress() > 0.0f && phase2.moduleRevealProgress() < 1.0f);

		// Phase 3 (1.00 s): steady damage summary with full spall, clean cutaway, and prioritized callouts.
		ProjectedXRay steady = XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 1.0f).orElseThrow();
		assertEquals(1L, XRayProjection.cacheMissCount());
		assertEquals(3L, XRayProjection.cacheHitCount());
		assertEquals(1.0f, steady.alpha(), 1e-4f);
		assertEquals(1.0f, steady.spallProgress(), 1e-4f);
		assertEquals(1.0f, steady.moduleRevealProgress(), 1e-4f);
		assertFalse(steady.cutawaySpans().isEmpty(), "Expected cached horizontal cutaway silhouette spans");
		assertTrue(steady.barrelSegment() != null, "Expected crisp main cannon barrel segment");
		assertFalse(steady.modules().isEmpty());
		assertFalse(steady.hullOutline().isEmpty());
		assertFalse(steady.turretOutline().isEmpty());
		assertTrue(steady.hullOutline().size() <= 24, "Cutaway hull contour must stay clean, got " + steady.hullOutline().size());
		assertTrue(steady.turretOutline().size() <= 16, "Cutaway turret contour must stay clean, got " + steady.turretOutline().size());
		assertEquals(3, steady.pathPoints().size());
		assertEquals(2, steady.spallRays().size());
		assertEquals(VerdictKind.PENETRATION, steady.verdictKind());
		assertEquals("ПРОБИТИЕ", steady.verdictLabel());
		assertEquals(4, steady.damagedCallouts().size());
		assertEquals("КАЗЁННИК", steady.damagedCallouts().get(0).tag());
		assertEquals(DamageTier.DESTROYED, steady.damagedCallouts().get(0).tier());
		assertEquals("НАВОДЧИК", steady.damagedCallouts().get(1).tag());
		assertEquals("ПОГОН", steady.damagedCallouts().get(2).tag());
		assertEquals("ДВИГ.", steady.damagedCallouts().get(3).tag());

		// Spall rays at 0.40 s must be strictly shorter than full spall rays at 1.00 s.
		float lenPhase2 = segLength(phase2.spallRays().getFirst());
		float lenSteady = segLength(steady.spallRays().getFirst());
		assertTrue(lenPhase2 < lenSteady, "Spall rays should expand over 0.22..0.60 s");

		assertInBounds(steady.entryPoint()[0], steady.entryPoint()[1], w, h);
		for (float[] pt : steady.pathPoints()) {
			assertInBounds(pt[0], pt[1], w, h);
		}
		for (ProjectedSegment seg : steady.spallRays()) {
			assertInBounds(seg.x0(), seg.y0(), w, h);
			assertInBounds(seg.x1(), seg.y1(), w, h);
		}
		for (ProjectedModule mod : steady.modules()) {
			assertInBounds(mod.centerX() - mod.halfW(), mod.centerY() - mod.halfH(), w, h);
			assertInBounds(mod.centerX() + mod.halfW(), mod.centerY() + mod.halfH(), w, h);
		}

		// Verify 4 damage color tiers.
		assertEquals(DamageTier.HEALTHY, XRayProjection.classifyDamage(0.85f, false));
		assertEquals(DamageTier.LIGHT_DAMAGE, XRayProjection.classifyDamage(0.50f, false));
		assertEquals(DamageTier.HEAVY_DAMAGE, XRayProjection.classifyDamage(0.25f, false));
		assertEquals(DamageTier.DESTROYED, XRayProjection.classifyDamage(0.0f, true));
		int healthy = XRayProjection.moduleColorArgb(0.85f, false);
		int yellow = XRayProjection.moduleColorArgb(0.50f, false);
		int orange = XRayProjection.moduleColorArgb(0.25f, false);
		int destroyed = XRayProjection.moduleColorArgb(0.0f, true);
		assertNotEquals(healthy, yellow);
		assertNotEquals(yellow, orange);
		assertNotEquals(orange, destroyed);

		// Phase 4 (3.80 s): smooth fade-out over 3.40..4.00 s, expired at >= 4.00 s.
		ProjectedXRay fading = XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 3.80f).orElseThrow();
		assertTrue(fading.alpha() > 0.0f && fading.alpha() < 1.0f, "Expected fade at 3.80 s, got " + fading.alpha());
		assertTrue(XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 4.00f).isEmpty());
		assertTrue(XRayProjection.project(hit, abrams.spec(), abrams.geo(), w, h, 5.50f).isEmpty());
	}

	@Test
	void orientsCameraToStruckSideAndComputesVerdictLabels() {
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");

		XRayHit leftSideHit = new XRayHit(
			7, "m1a2_sepv3_abrams", "m829a4", ImpactKind.PENETRATION,
			0.0f, 0.0f,
			new float[] {-1.8f, 1.1f, 0.0f},
			List.of(new float[] {-1.8f, 1.1f, 0.0f}, new float[] {0.5f, 1.1f, 0.0f}),
			List.of(),
			List.of(new ModuleDamageDelta("hull_ammo", 0.0f, 120.0f, true)),
			120.0f, 700.0f, true, Optional.empty(), false
		);
		XRayHit rightSideHit = new XRayHit(
			7, "m1a2_sepv3_abrams", "m829a4", ImpactKind.RICOCHET,
			0.0f, 0.0f,
			new float[] {1.8f, 1.1f, 0.0f},
			List.of(new float[] {1.8f, 1.1f, 0.0f}, new float[] {-0.5f, 1.1f, 0.0f}),
			List.of(),
			List.of(),
			820.0f, 700.0f, false, Optional.empty(), false
		);
		XRayHit crewKoHit = new XRayHit(
			7, "m1a2_sepv3_abrams", "m829a4", ImpactKind.PENETRATION,
			0.0f, 0.0f,
			new float[] {0.0f, 1.6f, -2.5f},
			List.of(new float[] {0.0f, 1.6f, -2.5f}, new float[] {0.0f, 1.5f, 0.5f}),
			List.of(),
			List.of(new ModuleDamageDelta("driver", 0.0f, 100.0f, true)),
			340.0f, 700.0f, true, Optional.empty(), false
		);

		float leftYaw = XRayProjection.computeStruckSideViewYawRad(leftSideHit);
		float rightYaw = XRayProjection.computeStruckSideViewYawRad(rightSideHit);
		assertTrue(Math.sin(leftYaw) < -0.2, "Left-side hit should view from -X side, yaw=" + leftYaw);
		assertTrue(Math.sin(rightYaw) > 0.2, "Right-side hit should view from +X side, yaw=" + rightYaw);
		assertNotEquals(leftYaw, rightYaw, 0.5f);

		assertEquals(VerdictKind.AMMO_RACK, XRayProjection.classifyVerdict(leftSideHit, abrams.spec()));
		assertEquals(VerdictKind.RICOCHET, XRayProjection.classifyVerdict(rightSideHit, abrams.spec()));
		assertEquals(VerdictKind.CREW_KO, XRayProjection.classifyVerdict(crewKoHit, abrams.spec()));
		assertEquals("БОЕУКЛАДКА", XRayProjection.verdictLabel(leftSideHit, abrams.spec()));
		assertEquals("РИКОШЕТ", XRayProjection.verdictLabel(rightSideHit, abrams.spec()));
		assertEquals("ЭКИПАЖ ВЫБИТ", XRayProjection.verdictLabel(crewKoHit, abrams.spec()));

		// Verify War Thunder hit-cam structured damage icon & crew summary extraction.
		XRayHit comboHit = new XRayHit(
			7, "m1a2_sepv3_abrams", "m829a4", ImpactKind.PENETRATION,
			0.0f, 0.0f,
			new float[] {0.1f, 1.8f, -2.0f},
			List.of(new float[] {0.1f, 1.8f, -2.0f}, new float[] {0.1f, 1.7f, 1.2f}),
			List.of(),
			List.of(
				new ModuleDamageDelta("engine", 20.0f, 260.0f, false),
				new ModuleDamageDelta("breech", 0.0f, 180.0f, true),
				new ModuleDamageDelta("driver", 0.0f, 100.0f, true),
				new ModuleDamageDelta("gunner", 35.0f, 100.0f, false)
			),
			320.0f, 700.0f, false, Optional.empty(), false
		);
		HitcamDamageSummary summary = XRayProjection.extractHitcamDamageSummary(comboHit, abrams.spec());
		assertEquals(2, summary.moduleIcons().size());
		assertEquals(MiniIcon.BREECH, summary.moduleIcons().get(0).icon());
		assertEquals(DamageTier.DESTROYED, summary.moduleIcons().get(0).tier());
		assertEquals(MiniIcon.ENGINE, summary.moduleIcons().get(1).icon());
		assertEquals(2, summary.crewEntries().size());
		assertEquals("мехвод", summary.crewEntries().get(0).label());
		assertEquals("наводчик", summary.crewEntries().get(1).label());
		assertEquals(1, summary.knockedOutCrewCount());

		// Verify anti-clutter spall cap limits dense 18-ray server cones to at most 10 clean rays.
		List<SpallRay> manyRays = new java.util.ArrayList<>(18);
		for (int i = 0; i < 18; i++) {
			float ang = (float) (i * 0.25 - 2.0);
			manyRays.add(new SpallRay(
				new float[] {0.0f, 1.8f, -1.2f},
				new float[] {(float) Math.sin(ang) * 0.7f, 1.8f + (i % 3 - 1) * 0.15f, 0.4f}
			));
		}
		XRayHit denseSpallHit = new XRayHit(
			7, "m1a2_sepv3_abrams", "m829a4", ImpactKind.PENETRATION,
			0.0f, 0.0f,
			new float[] {0.0f, 1.8f, -1.8f},
			List.of(new float[] {0.0f, 1.8f, -1.8f}, new float[] {0.0f, 1.8f, 0.5f}),
			manyRays,
			List.of(new ModuleDamageDelta("bustle_ammo", 0.0f, 120.0f, true)),
			520.0f, 720.0f, true, Optional.empty(), false
		);
		ProjectedXRay capped = XRayProjection.project(
			denseSpallHit, abrams.spec(), abrams.geo(), XRayProjection.DEFAULT_WIDTH, XRayProjection.DEFAULT_HEIGHT, 1.0f
		).orElseThrow();
		assertEquals(XRayProjection.MAX_SPALL_RAYS, capped.spallRays().size());
		List<ModuleCallout> ammoCallouts = capped.damagedCallouts();
		assertEquals(1, ammoCallouts.size());
		assertEquals("БК", ammoCallouts.getFirst().tag());
	}

	@Test
	void derivesXRayBarrelBreechFromBarrelPivotForLongL55A1LeopardGun() {
		VehicleAssets leo = new VehicleAssetRegistry().get("leopard_2a7v");
		var bones = com.sector0.client.model.VehicleRigSolver.solveHullLocalBones(
			leo.geo(), leo.spec(), com.sector0.client.model.VehicleRigSolver.RigPose.rest()
		);
		Vector3f[] endpoints = XRayProjection.buildBarrelEndpoints(leo.spec(), leo.geo(), bones);
		assertTrue(endpoints != null && endpoints.length == 2);
		float barrelLenM = endpoints[0].distance(endpoints[1]);
		// Leopard 2A7V L/55A1 barrel runs from pivot Z=-32u to muzzle Z=-114.4u => 82.4u = 5.15 m (> 4.0m old 64u hardcode!).
		assertEquals(-32.0f / 16.0f, endpoints[0].z, 1e-3f, "breech Z must match barrel bone pivot Z");
		assertEquals(-114.4f / 16.0f, endpoints[1].z, 1e-3f, "muzzle Z must match weapon muzzle_pos Z");
		assertTrue(barrelLenM > 5.0f, "L/55A1 barrel length must exceed 5.0 m, got " + barrelLenM);
	}

	@ParameterizedTest
	@CsvSource({
		"pzh_2000,      fire_control_computer, СУО,    4, true",
		"msta_s_2s19m2, spade_jack,            СОШНИК, 4, true",
		"bm21_grad,     wheel_tire_fl,         КОЛЕСО, 3, false",
		"m142_himars,   rocket_pod_main,       ПАКЕТ,  3, false"
	})
	void projects2DXRayCleanlyForAllFourArtilleryAndMlrsVehiclesWithNewModuleTags(
		String specId, String hitModuleId, String expectedTag, int expectedCrew, boolean expectBarrel
	) {
		VehicleAssets va = new VehicleAssetRegistry().get(specId);
		XRayHit hit = new XRayHit(
			99, specId, "l15a2_155_he", ImpactKind.PENETRATION,
			0.25f, 0.35f,
			new float[] {0.0f, 2.0f, -1.5f},
			List.of(new float[] {0.0f, 2.0f, -1.5f}, new float[] {0.0f, 1.8f, 1.0f}),
			List.of(new SpallRay(new float[] {0.0f, 1.9f, -0.5f}, new float[] {0.4f, 1.7f, 0.8f})),
			List.of(
				new ModuleDamageDelta(hitModuleId, 0.0f, 100.0f, true),
				new ModuleDamageDelta("fire_control_computer", 30.0f, 90.0f, false)
			),
			20.0f, 78.0f,
			false, Optional.empty(), false
		);

		XRayProjection.clearCacheForTests();
		int w = XRayProjection.DEFAULT_WIDTH;
		int h = XRayProjection.DEFAULT_HEIGHT;
		ProjectedXRay proj = XRayProjection.project(hit, va.spec(), va.geo(), w, h, 1.0f).orElseThrow();

		assertFalse(proj.cutawaySpans().isEmpty(), "expected cutaway spans for " + specId);
		assertFalse(proj.hullOutline().isEmpty(), "expected hull outline for " + specId);
		assertFalse(proj.turretOutline().isEmpty(), "expected turret/launcher outline for " + specId);
		assertEquals(expectBarrel, proj.barrelSegment() != null, "barrel presence mismatch for " + specId);
		assertFalse(proj.modules().isEmpty(), "expected projected modules for " + specId);
		for (ProjectedModule mod : proj.modules()) {
			assertInBounds(mod.centerX() - mod.halfW(), mod.centerY() - mod.halfH(), w, h);
			assertInBounds(mod.centerX() + mod.halfW(), mod.centerY() + mod.halfH(), w, h);
		}
		assertEquals(expectedTag, XRayProjection.formatModuleCalloutTag(hitModuleId));
		assertEquals("ОПОРЫ", XRayProjection.formatModuleCalloutTag("outrigger_jacks"));

		HitcamDamageSummary summary = XRayProjection.extractHitcamDamageSummary(hit, va.spec());
		assertEquals(expectedCrew, summary.totalCrewInSpec(), "total crew mismatch for " + specId);
		assertFalse(summary.moduleIcons().isEmpty(), "expected damaged module icon for " + specId);

		if ("rocket_pod_main".equals(hitModuleId)) {
			assertEquals(VerdictKind.AMMO_RACK, XRayProjection.classifyVerdict(hit, va.spec()));
			assertEquals("БОЕУКЛАДКА", XRayProjection.verdictLabel(hit, va.spec()));
		}
	}

	private static float segLength(ProjectedSegment s) {
		return (float) Math.hypot(s.x1() - s.x0(), s.y1() - s.y0());
	}

	private static void assertInBounds(float x, float y, int w, int h) {
		assertTrue(x >= 0.0f && x <= w, "x out of [0.." + w + "]: " + x);
		assertTrue(y >= 0.0f && y <= h, "y out of [0.." + h + "]: " + y);
	}
}

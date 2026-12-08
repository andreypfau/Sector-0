package com.sector0.client.hud;

import static org.junit.jupiter.api.Assertions.assertArrayEquals;
import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.hud.HudIconAtlas.ActionIcon;
import com.sector0.client.hud.HudIconAtlas.MiniIcon;
import com.sector0.client.hud.Sector0HudRenderer.HudLayout;
import com.sector0.client.hud.VehicleHologramRenderer.HealthTier;
import com.sector0.client.hud.VehicleHologramRenderer.ProjectedHologram;
import com.sector0.client.hud.VehicleHologramRenderer.ProjectedQuad;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.DamageVisualTier;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.InternalBox;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModelBounds;
import com.sector0.client.hud.VehicleXRay3DMeshBuilder.ModuleVisualState;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleRigSolver;
import com.sector0.client.model.VehicleRigSolver.RigPose;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import java.util.HashMap;
import java.util.Map;
import org.joml.Matrix4f;
import org.joml.Vector3f;
import com.sector0.client.protocol.Sector0Flags;
import com.sector0.client.protocol.Sector0Messages.ModuleStatusEntry;
import com.sector0.client.qa.QaTelemetryCollector;
import com.sector0.client.qa.QaTelemetryCollector.HudOverlap;
import com.sector0.client.qa.QaTelemetryCollector.HudRect;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class VehicleHologramAndHudTest {

	@Test
	void projects3DHologramInBoundsAndRotatesTurretIndependentlyOfHull() {
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		int w = VehicleHologramRenderer.DEFAULT_WIDTH;
		int h = VehicleHologramRenderer.DEFAULT_HEIGHT;

		ProjectedHologram straight = VehicleHologramRenderer.project(
			abrams.spec(), abrams.geo(),
			0.0f, 0.0f,
			List.of(), 0, 0b1111,
			w, h
		);
		ProjectedHologram turned = VehicleHologramRenderer.project(
			abrams.spec(), abrams.geo(),
			(float) (Math.PI * 0.5), 0.2f,
			List.of(), 0, 0b1111,
			w, h
		);

		assertEquals(84, w);
		assertEquals(84, h);
		assertFalse(straight.hullQuads().isEmpty());
		assertFalse(straight.trackQuads().isEmpty());
		assertFalse(straight.moduleQuads().isEmpty());
		assertFalse(straight.turretQuads().isEmpty());
		assertFalse(straight.barrelQuads().isEmpty());
		int totalDiagramRects = straight.hullLayerRects().size() + straight.turretLayerRects().size();
		assertTrue(totalDiagramRects <= 28, "Top-down status diagram must stay ultra-fast (<40 draws), rects=" + totalDiagramRects);

		assertAllQuadsInBounds(straight, w, h);
		assertAllQuadsInBounds(turned, w, h);

		// Hull geometry and hull-mounted modules must remain completely fixed when turret rotates.
		float[] hullStraight = groupAverageCenter(straight.hullQuads(), "hull_core");
		float[] hullTurned = groupAverageCenter(turned.hullQuads(), "hull_core");
		assertEquals(hullStraight[0], hullTurned[0], 1e-4f);
		assertEquals(hullStraight[1], hullTurned[1], 1e-4f);

		float[] engineStraight = groupAverageCenter(straight.moduleQuads(), "engine");
		float[] engineTurned = groupAverageCenter(turned.moduleQuads(), "engine");
		assertEquals(engineStraight[0], engineTurned[0], 1e-4f);
		assertEquals(engineStraight[1], engineTurned[1], 1e-4f);

		// Rotating turret +90 deg left must significantly displace barrel, turret cheeks, and bustle_ammo.
		float[] barrelStraight = groupAverageCenter(straight.barrelQuads(), "main_barrel");
		float[] barrelTurned = groupAverageCenter(turned.barrelQuads(), "main_barrel");
		double barrelShift = Math.hypot(barrelTurned[0] - barrelStraight[0], barrelTurned[1] - barrelStraight[1]);
		assertTrue(barrelShift > 8.0, "Expected barrel to shift >8 px on 90-deg traverse, got " + barrelShift);

		float[] bustleStraight = groupAverageCenter(straight.moduleQuads(), "bustle_ammo");
		float[] bustleTurned = groupAverageCenter(turned.moduleQuads(), "bustle_ammo");
		double bustleShift = Math.hypot(bustleTurned[0] - bustleStraight[0], bustleTurned[1] - bustleStraight[1]);
		assertTrue(bustleShift > 4.0, "Expected turret-mounted bustle_ammo to rotate with turret, shift=" + bustleShift);

		// Tightened projection padding keeps 120mm barrel strictly inside the circular backdrop pad at all yaw angles.
		for (int deg : new int[] {0, 90, 180, 270}) {
			ProjectedHologram hdg = VehicleHologramRenderer.project(
				abrams.spec(), abrams.geo(), (float) Math.toRadians(deg), 0.0f, List.of(), 0, 0b1111, w, h
			);
			for (ProjectedQuad q : hdg.barrelQuads()) {
				for (float y : new float[] {q.y0(), q.y1(), q.y2(), q.y3()}) {
					assertTrue(y >= 6.0f && y <= h - 6.0f, "barrel y clipped outside backdrop at " + deg + " deg: " + y);
				}
				for (float x : new float[] {q.x0(), q.x1(), q.x2(), q.x3()}) {
					assertTrue(x >= 6.0f && x <= w - 6.0f, "barrel x clipped outside backdrop at " + deg + " deg: " + x);
				}
			}
		}
	}

	@Test
	void formatsRcwsAndEmptyAmmoSlotsCleanlyAndPreventsCompassEdgeGlyphClipping() {
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		WeaponDef rcws = abrams.spec().findWeapon("crows_m2").orElseThrow();
		assertEquals("M2HB 12.7", Sector0HudRenderer.compactRcwsLabel(rcws));
		assertEquals("ГОТОВ", Sector0HudRenderer.formatWeaponSlotCount(WeaponRole.RCWS_MG, true, false, 42));
		assertEquals("42", Sector0HudRenderer.formatWeaponSlotCount(WeaponRole.MAIN_CANNON, true, false, 42));
		assertEquals("ПОВР", Sector0HudRenderer.formatWeaponSlotCount(WeaponRole.MAIN_CANNON, true, true, 42));
		assertEquals("---", Sector0HudRenderer.formatWeaponSlotCount(WeaponRole.MAIN_CANNON, false, false, 42));
		assertEquals("0", Sector0HudRenderer.formatWeaponSlotCount(WeaponRole.MAIN_CANNON, false, false, 0));

		// Compass edge margin check prevents clipped half-glyphs like "N|".
		assertTrue(Sector0HudRenderer.fitsInsideCompass(103, 6, 100, 280));
		assertFalse(Sector0HudRenderer.fitsInsideCompass(101, 6, 100, 280));
		assertFalse(Sector0HudRenderer.fitsInsideCompass(274, 6, 100, 280));
		assertTrue(Sector0HudRenderer.fitsInsideCompass(271, 6, 100, 280));
	}

	@Test
	void mapsModuleAndTrackDamageTiersWithMutedNonNeonUndamagedPalette() {
		assertEquals(HealthTier.UNDAMAGED, VehicleHologramRenderer.classifyHealth(0.95f, false));
		assertEquals(HealthTier.LIGHT_DAMAGE, VehicleHologramRenderer.classifyHealth(0.70f, false));
		assertEquals(HealthTier.HEAVY_DAMAGE, VehicleHologramRenderer.classifyHealth(0.25f, false));
		assertEquals(HealthTier.DESTROYED, VehicleHologramRenderer.classifyHealth(0.0f, true));

		int undamaged = VehicleHologramRenderer.moduleFillColor(HealthTier.UNDAMAGED, false);
		int light = VehicleHologramRenderer.moduleFillColor(HealthTier.LIGHT_DAMAGE, false);
		int heavy = VehicleHologramRenderer.moduleFillColor(HealthTier.HEAVY_DAMAGE, false);
		int destroyed = VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false);

		assertNotEquals(undamaged, light);
		assertNotEquals(light, heavy);
		assertNotEquals(heavy, destroyed);

		// Undamaged hologram modules must be muted translucent steel-slate (NOT bright neon green).
		int uAlpha = (undamaged >>> 24) & 0xFF;
		int uR = (undamaged >>> 16) & 0xFF;
		int uG = (undamaged >>> 8) & 0xFF;
		int uB = undamaged & 0xFF;
		assertTrue(uAlpha < 0x90, "Undamaged module alpha should be translucent, got 0x" + Integer.toHexString(uAlpha));
		assertTrue(uG - uR < 40 && uG - uB < 40, "Undamaged module must not be neon green: rgb=" + uR + "," + uG + "," + uB);

		// Destroyed outline must be vivid crimson-red.
		int dEdge = VehicleHologramRenderer.moduleOutlineColor(HealthTier.DESTROYED);
		int dR = (dEdge >>> 16) & 0xFF;
		int dG = (dEdge >>> 8) & 0xFF;
		int dB = dEdge & 0xFF;
		assertTrue(dR > 200 && dG < 80 && dB < 80, "Destroyed outline must be bright red");

		// Track damage must highlight left and right tracks independently.
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		ProjectedHologram pristine = VehicleHologramRenderer.project(
			abrams.spec(), abrams.geo(), 0.0f, 0.0f, List.of(), 0, 0b1111, 84, 84
		);
		ProjectedHologram trackHit = VehicleHologramRenderer.project(
			abrams.spec(), abrams.geo(), 0.0f, 0.0f,
			List.of(
				new ModuleStatusEntry("left_track", 0.30f, false),
				new ModuleStatusEntry("right_track", 0.0f, true)
			),
			0, 0b1111, 84, 84
		);

		assertEquals(HealthTier.UNDAMAGED, pristine.leftTrackTier());
		assertEquals(HealthTier.UNDAMAGED, pristine.rightTrackTier());
		assertEquals(HealthTier.HEAVY_DAMAGE, trackHit.leftTrackTier());
		assertEquals(HealthTier.DESTROYED, trackHit.rightTrackTier());

		int pristineLeftColor = firstGroupFill(pristine.trackQuads(), "left_track");
		int damagedLeftColor = firstGroupFill(trackHit.trackQuads(), "left_track");
		int destroyedRightColor = firstGroupFill(trackHit.trackQuads(), "right_track");
		assertNotEquals(pristineLeftColor, damagedLeftColor);
		assertNotEquals(damagedLeftColor, destroyedRightColor);
	}

	@Test
	void samplesSegmentedAimingCircleWithCardinalGapsAndRadialReloadArcSweep() {
		int cx = 320;
		int cy = 180;
		int r = Sector0HudRenderer.OUTER_RETICLE_RADIUS_PX;

		List<int[]> ring = Sector0HudRenderer.sampleSegmentedCirclePixels(cx, cy, r);
		assertTrue(ring.size() >= 48, "Segmented circle should have crisp arc coverage, got " + ring.size());

		boolean qPP = false, qNP = false, qNN = false, qPN = false;
		for (int[] pt : ring) {
			int dx = pt[0] - cx;
			int dy = pt[1] - cy;
			double dist = Math.hypot(dx, dy);
			assertEquals(r, dist, 1.35, "Circle point off radius");
			// Cardinal gaps must remain open (no pixels within +/-4 px of exact cardinal axes).
			assertFalse(Math.abs(dx) <= 4 || Math.abs(dy) <= 4,
				"Segmented circle must keep cardinal gaps open, found dx=" + dx + " dy=" + dy);
			if (dx > 0 && dy > 0) qPP = true;
			if (dx < 0 && dy > 0) qNP = true;
			if (dx < 0 && dy < 0) qNN = true;
			if (dx > 0 && dy < 0) qPN = true;
		}
		assertTrue(qPP && qNP && qNN && qPN, "Segmented circle must populate all 4 diagonal quadrants");

		// Reload arc sweep at 0.0, 0.5, 1.0
		assertTrue(Sector0HudRenderer.sampleReloadArcPixels(cx, cy, 11.0f, 0.0f).isEmpty());

		List<int[]> halfArc = Sector0HudRenderer.sampleReloadArcPixels(cx, cy, 11.0f, 0.5f);
		assertFalse(halfArc.isEmpty());
		for (int[] pt : halfArc) {
			assertTrue(pt[0] >= cx - 1, "50% clockwise reload arc from 12 o'clock should stay on right half, x=" + pt[0]);
		}

		List<int[]> fullArc = Sector0HudRenderer.sampleReloadArcPixels(cx, cy, 11.0f, 1.0f);
		assertTrue(fullArc.size() > halfArc.size() * 1.6, "100% reload arc must sweep full 360 deg");
		boolean hasLeft = false;
		boolean hasRight = false;
		for (int[] pt : fullArc) {
			if (pt[0] < cx - 5) hasLeft = true;
			if (pt[0] > cx + 5) hasRight = true;
		}
		assertTrue(hasLeft && hasRight);

		// Reload arc color progression: red (0.0) -> amber (0.95) -> ready green (1.0)
		int c0 = Sector0HudRenderer.reloadArcColor(0.0f, false, false);
		int c50 = Sector0HudRenderer.reloadArcColor(0.5f, false, false);
		int c100 = Sector0HudRenderer.reloadArcColor(1.0f, false, false);
		int cDisabled = Sector0HudRenderer.reloadArcColor(1.0f, true, false);
		assertNotEquals(c0, c50);
		assertNotEquals(c50, c100);
		assertEquals(c0, cDisabled);
	}

	@Test
	void circularScopeApertureIsAspectIndependentOnUltrawideAndLeadRingStaysInBounds() {
		int r16x9 = Sector0HudRenderer.computeOpticsCircleRadius(1920, 1080);
		int r21x9 = Sector0HudRenderer.computeOpticsCircleRadius(2560, 1080);
		assertEquals(r16x9, r21x9, "Scope circle radius must depend strictly on screenH, not stretched on 21:9");
		assertEquals(Math.round(1080 * 0.485f), r21x9);

		// Center lead = screen center
		int[] center = Sector0HudRenderer.projectGunnerLeadPixels(0.0f, 0.0f, 70.0f, 1280, 540);
		assertEquals(640, center[0]);
		assertEquals(270, center[1]);

		// Positive yaw leads right (+X), positive pitch leads down (+Y)
		int[] led = Sector0HudRenderer.projectGunnerLeadPixels(10.0f, 6.0f, 70.0f, 1280, 540);
		assertTrue(led[0] > 640, "positive leadYawDeg must project right (+X), got " + led[0]);
		assertTrue(led[1] > 270, "positive leadPitchDeg must project down (+Y), got " + led[1]);

		// Extreme zoomed lead must stay clamped cleanly inside circular scope aperture
		int[] extreme = Sector0HudRenderer.projectGunnerLeadPixels(18.0f, 12.0f, 7.0f, 1280, 540);
		double distFromCenter = Math.hypot(extreme[0] - 640, extreme[1] - 270);
		assertTrue(distFromCenter <= Sector0HudRenderer.computeOpticsCircleRadius(1280, 540) - 9.0,
			"lead ring must stay inside circular aperture, dist=" + distFromCenter);
	}

	@Test
	void hudLayoutHasZeroOverlapsAcrossAllResolutionsAndGuiScales() {
		int[][] viewports = {
			{427, 240},   // 1280x720 @ GUI scale 3
			{480, 270},   // 1920x1080 @ GUI scale 4
			{640, 360},   // 1280x720 @ GUI scale 2 & 1920x1080 @ GUI scale 3
			{853, 360},   // 2560x1080 21:9 @ GUI scale 3
			{960, 540},   // 1920x1080 @ GUI scale 2
			{1280, 540},  // 2560x1080 21:9 @ GUI scale 2
			{1280, 720},  // native 720p
			{1920, 1080}, // native 1080p
			{2560, 1080}  // native 21:9 ultrawide
		};

		for (int[] vp : viewports) {
			int w = vp[0];
			int h = vp[1];

			// 1. Seated 3rd-person with X-Ray + Medical active simultaneously
			HudLayout thirdPerson = Sector0HudRenderer.computeLayout(w, h, true, false, 0, true, true, false, 0);
			assertNoOverlapsAndInScreen("3p " + w + "x" + h, thirdPerson, w, h);

			// 2. Seated 1st-person Optics with X-Ray + Medical active simultaneously
			HudLayout firstPerson = Sector0HudRenderer.computeLayout(w, h, true, true, 118, true, true, false, 0);
			assertNoOverlapsAndInScreen("1p " + w + "x" + h, firstPerson, w, h);
			assertNotNull(firstPerson.compass());
			assertNotNull(firstPerson.opticsHeader());
			assertTrue(
				firstPerson.opticsHeader().y() >= firstPerson.compass().y() + firstPerson.compass().h() + 4,
				"Optics header must sit cleanly below compass heading at " + w + "x" + h
			);

			// 3. On-foot with boarding prompt + X-Ray + Medical active simultaneously
			HudLayout onFoot = Sector0HudRenderer.computeLayout(w, h, false, false, 0, true, true, true, 148);
			assertNoOverlapsAndInScreen("onfoot " + w + "x" + h, onFoot, w, h);
			assertNotNull(onFoot.enterPrompt());
		}
	}

	@Test
	void buildsDetailed3DXRayModulesCubicMinecraftCrewmenLiveAmmoDepletionAndHudIcons() {
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		RigPose restPose = new RigPose(0.0f, 0.0f, 0.0f, 0.0f, new float[7], new float[7], 0.0f, 0.0f, false);
		Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(abrams.geo(), abrams.spec(), restPose);

		ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(abrams.geo(), abrams.spec(), bones);
		assertTrue(bounds.radiusM() >= 3.2f && bounds.radiusM() <= 6.8f, "Abrams 3D radius out of range: " + bounds.radiusM());
		assertTrue(bounds.halfZ() > bounds.halfX(), "Abrams length must exceed width");

		Map<String, ModuleVisualState> states = new HashMap<>();
		states.put("gunner", new ModuleVisualState(DamageVisualTier.HEAVY, true, 1.0f));
		states.put("engine", new ModuleVisualState(DamageVisualTier.DESTROYED, true, 1.0f));

		List<InternalBox> fullAmmo = VehicleXRay3DMeshBuilder.buildInternalModules(
			abrams.spec(), bones, states, 36, 6, true
		);
		List<InternalBox> lowAmmo = VehicleXRay3DMeshBuilder.buildInternalModules(
			abrams.spec(), bones, states, 6, 1, true
		);

		long crewBoxes = fullAmmo.stream().filter(InternalBox::isCrew).count();
		long gunnerOutlined = fullAmmo.stream()
			.filter(b -> "gunner".equals(b.moduleId()) && b.outlineArgb() != 0)
			.count();
		long driverOutlined = fullAmmo.stream()
			.filter(b -> "driver".equals(b.moduleId()) && b.outlineArgb() != 0)
			.count();
		long fullAmmoBoxes = fullAmmo.stream().filter(b -> b.kind() == ModuleKind.AMMO_RACK).count();
		long lowAmmoBoxes = lowAmmo.stream().filter(b -> b.kind() == ModuleKind.AMMO_RACK).count();

		assertTrue(crewBoxes >= 44, "Expected 4 multi-part cubic Minecraft seated tankers (>=44 boxes), got " + crewBoxes);
		assertTrue(gunnerOutlined >= 8, "Damaged gunner must emit War Thunder silhouette outline boxes, got " + gunnerOutlined);
		assertEquals(0, driverOutlined, "Intact driver must not emit damage outline");
		assertTrue(fullAmmoBoxes > lowAmmoBoxes + 8,
			"Depleting bustle/hull ammo must visually remove individual 3D shells (" + fullAmmoBoxes + " vs " + lowAmmoBoxes + ")");

		// Fresnel X-Ray shell shading: grazing silhouette edges must be more opaque & brighter than front-facing panels.
		int frontGlass = VehicleXRay3DMeshBuilder.computeFresnelShellColor(0x98A6B4, 0.14f, 0.48f, new Vector3f(0, 0, 1), 1.0f);
		int edgeRim = VehicleXRay3DMeshBuilder.computeFresnelShellColor(0x98A6B4, 0.14f, 0.48f, new Vector3f(1, 0, 0), 1.0f);
		assertTrue(((edgeRim >>> 24) & 0xFF) > ((frontGlass >>> 24) & 0xFF) + 50,
			"Fresnel silhouette edge must be significantly more opaque than front window");

		// Verify all 8 action bar icons & 8 X-Ray mini icons have clean non-empty pixel silhouettes.
		int[] actionPx = HudIconAtlas.generateActionAtlasPixels();
		assertEquals(HudIconAtlas.ACTION_ATLAS_W * HudIconAtlas.ACTION_ATLAS_H, actionPx.length);
		for (ActionIcon icon : ActionIcon.values()) {
			int opaque = 0;
			for (int y = 0; y < HudIconAtlas.ACTION_TILE_PX; y++) {
				for (int x = 0; x < HudIconAtlas.ACTION_TILE_PX; x++) {
					if (((actionPx[y * HudIconAtlas.ACTION_ATLAS_W + icon.uPx() + x] >>> 24) & 0xFF) > 128) {
						opaque++;
					}
				}
			}
			assertTrue(opaque >= 45, "Action icon " + icon + " must have clear pixel art, got " + opaque);
			assertEquals(0, (actionPx[icon.uPx()] >>> 24) & 0xFF, "Icon " + icon + " corner must be transparent");
		}

		int[] miniPx = HudIconAtlas.generateMiniAtlasPixels();
		assertEquals(HudIconAtlas.MINI_ATLAS_W * HudIconAtlas.MINI_ATLAS_H, miniPx.length);
		for (MiniIcon icon : MiniIcon.values()) {
			int opaque = 0;
			for (int y = 0; y < HudIconAtlas.MINI_TILE_PX; y++) {
				for (int x = 0; x < HudIconAtlas.MINI_TILE_PX; x++) {
					if (((miniPx[y * HudIconAtlas.MINI_ATLAS_W + icon.uPx() + x] >>> 24) & 0xFF) > 128) {
						opaque++;
					}
				}
			}
			assertTrue(opaque >= 20, "Mini X-Ray icon " + icon + " must have clear silhouette, got " + opaque);
		}
	}

	@Test
	void xrayVerdictPrioritizesOverpressureAndMeshBuilderHandlesBarrelAndOptics() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets abrams = assets.get("m1a2_sepv3_abrams");

		// Overpressure kill verdict label must surface OVERPRESSURE prominently.
		var opHit = new com.sector0.client.protocol.Sector0Messages.XRayHit(
			2, "m1a2_sepv3_abrams", "m908_he",
			com.sector0.client.protocol.Sector0Messages.ImpactKind.PENETRATION,
			0.0f, 0.0f,
			new float[] {0.0f, 2.35f, 0.0f},
			List.of(new float[] {0.0f, 2.35f, 0.0f}),
			List.of(),
			List.of(new com.sector0.client.protocol.Sector0Messages.ModuleDamageDelta("gunner", 0.0f, 100.0f, true)),
			35.0f, 55.0f,
			true,
			Optional.empty(),
			true
		);
		assertEquals(XRayProjection.VerdictKind.OVERPRESSURE, XRayProjection.classifyVerdict(opHit, abrams.spec()));
		assertEquals("ИЗБЫТОЧНОЕ ДАВЛЕНИЕ", XRayProjection.verdictLabel(opHit, abrams.spec()));
		assertEquals("ИЗБЫТ. ДАВЛЕНИЕ", Sector0HudRenderer.formatWarThunderVerdict(XRayProjection.VerdictKind.OVERPRESSURE, true));
		assertEquals("ПОДРЫВ БК", Sector0HudRenderer.formatWarThunderVerdict(XRayProjection.VerdictKind.AMMO_RACK, true));
		assertEquals("ЭКИПАЖ ВЫБИТ", Sector0HudRenderer.formatWarThunderVerdict(XRayProjection.VerdictKind.CREW_KO, true));
		assertEquals("РАНЕНИЕ ЭКИПАЖА", Sector0HudRenderer.formatWarThunderVerdict(XRayProjection.VerdictKind.CREW_KO, false));
		assertEquals(
			Sector0HudRenderer.verdictColor(XRayProjection.VerdictKind.AMMO_RACK),
			Sector0HudRenderer.verdictColor(XRayProjection.VerdictKind.OVERPRESSURE)
		);
		assertNotEquals(
			Sector0HudRenderer.verdictColor(XRayProjection.VerdictKind.PENETRATION),
			Sector0HudRenderer.verdictColor(XRayProjection.VerdictKind.RICOCHET)
		);
		assertEquals("СТВОЛ", XRayProjection.formatModuleCalloutTag("barrel_tube"));
		assertEquals("ОПТИКА", XRayProjection.formatModuleCalloutTag("gunner_optics"));

		// 3D X-Ray mesh builder must build boxes for CANNON_BARREL and OPTICS alongside standard modules.
		var rigPose = new com.sector0.client.model.VehicleRigSolver.RigPose(
			0.0f, 0.0f, 0.0f, 0.0f, new float[7], new float[7], 0.0f, 0.0f, false
		);
		var bones = com.sector0.client.model.VehicleRigSolver.solveHullLocalBones(abrams.geo(), abrams.spec(), rigPose);
		var boxes = VehicleXRay3DMeshBuilder.buildInternalModules(abrams.spec(), bones, Map.of(), 36, 6, false);
		assertTrue(boxes.stream().anyMatch(b -> b.kind() == com.sector0.client.model.VehicleSpec.ModuleKind.CANNON_BARREL),
			"expected 3D hologram/X-Ray geometry for CANNON_BARREL module");
		assertTrue(boxes.stream().anyMatch(b -> b.kind() == com.sector0.client.model.VehicleSpec.ModuleKind.OPTICS),
			"expected 3D hologram/X-Ray geometry for OPTICS module");
	}

	@Test
	void formatsWeaponBarFourSlotsNextBadgeMgBeltsLrfFcsAndNationReticles() {
		// 1) Dynamic 1..4 ammo slots, per-slot counts, and [NEXT] badge logic.
		assertEquals(3, Sector0HudRenderer.resolveWeaponSlotCount(List.of("m829a4", "m830a1", "m908_he")));
		assertEquals(4, Sector0HudRenderer.resolveWeaponSlotCount(List.of("3bm25", "3bk17m", "of412", "br412d")));
		assertEquals(4, Sector0HudRenderer.resolveWeaponSlotCount(List.of("a", "b", "c", "d", "e")));

		int[] perSlot = {24, 10, 8, 4};
		assertEquals(24, Sector0HudRenderer.formatPerSlotCount(perSlot, 0, 42));
		assertEquals(8, Sector0HudRenderer.formatPerSlotCount(perSlot, 2, 42));
		assertEquals(4, Sector0HudRenderer.formatPerSlotCount(perSlot, 3, 42));
		assertEquals(42, Sector0HudRenderer.formatPerSlotCount(new int[0], 0, 42));

		assertFalse(Sector0HudRenderer.isNextQueuedSlot(0, 0, 0));
		assertFalse(Sector0HudRenderer.isNextQueuedSlot(0, 1, 0));
		assertTrue(Sector0HudRenderer.isNextQueuedSlot(0, 1, 1));
		assertFalse(Sector0HudRenderer.isNextQueuedSlot(0, 1, 2));

		// 2) Coax / RCWS MG belt counter + reload progress formatting.
		assertEquals("200/2000", Sector0HudRenderer.formatMgCounter(200, 2000, 0.0f));
		assertEquals("100/400", Sector0HudRenderer.formatMgCounter(100, 400, 1.0f));
		assertEquals("ЗРД 50%", Sector0HudRenderer.formatMgCounter(0, 1800, 0.50f));

		// 3) Optics header: FLIR Gen-3 + LRF [FCS], OPTICS DMG warning, and Hunter-Killer banner.
		VehicleAssets abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams");
		var gunnerOptic = abrams.spec().findOptic("gunner_primary").orElseThrow();
		assertEquals(com.sector0.client.model.VehicleSpec.ReticleStyle.NATO_ABRAMS,
			Sector0HudRenderer.resolveReticleStyle(gunnerOptic));

		var optics = new com.sector0.client.input.OpticsState();
		optics.setFirstPersonOptics(true);
		optics.cycleSensorMode(gunnerOptic); // NVG
		optics.cycleSensorMode(gunnerOptic); // FLIR

		var lrfState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			1, 50, new double[] {0, 64, 0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[7], new float[7], 0f, 0f, 0f, 0f, new float[1],
			Optional.of(42.0f), 1.0f, Optional.empty(),
			com.sector0.client.protocol.Sector0Flags.FLAG_STABILIZER,
			1, 36, 6, 8, 2, 0b1111, List.of(),
			0, new int[] {24, 10, 8}, new int[] {0, 200, 100}, new int[] {0, 2000, 400},
			new float[] {0f, 0f, 0f}, 0, 0.0f, Optional.of(42.0f)
		);
		String flirLrfHdr = Sector0HudRenderer.buildOpticsHeaderText(optics, gunnerOptic, lrfState);
		assertTrue(flirLrfHdr.contains("ТПВ 3П"), "expected ТПВ 3П tag, got: " + flirLrfHdr);
		assertTrue(flirLrfHdr.contains("Д/М 42м [СУО]"), "expected Д/М 42м [СУО] tag, got: " + flirLrfHdr);

		var opticsDmgState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			1, 51, new double[] {0, 64, 0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[7], new float[7], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(),
			com.sector0.client.protocol.Sector0Flags.FLAG_OPTICS_DAMAGED,
			0, 36, 6, 8, 2, 0b1111, List.of(),
			0, new int[] {24, 10, 8}, new int[0], new int[0], new float[0], 0, 0.0f, Optional.empty()
		);
		String dmgHdr = Sector0HudRenderer.buildOpticsHeaderText(optics, gunnerOptic, opticsDmgState);
		assertTrue(dmgHdr.contains("ОПТИКА ПОВР."), "expected ОПТИКА ПОВР. warning, got: " + dmgHdr);

		optics.setFirstPersonOptics(false);
		optics.setHunterKillerActive(true);
		String hkHdr = Sector0HudRenderer.buildOpticsHeaderText(optics, gunnerOptic, lrfState);
		assertTrue(hkHdr.contains("КОМАНДИР ДУБЛЬ"), "expected КОМАНДИР ДУБЛЬ banner, got: " + hkHdr);
		assertFalse(hkHdr.contains("CITV"), "HUD header must use nation-neutral Russian label, got: " + hkHdr);
		assertTrue(hkHdr.contains("НАВЕСТИ"), "expected НАВЕСТИ hint, got: " + hkHdr);
	}

	@Test
	void multiTankHologramMatchesByModuleKindAndBlowoutPanelAndScalesDualHullAmmoRacks() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets t72 = assets.get("t72b3");
		VehicleAssets t55 = assets.get("t55am");
		VehicleAssets t90 = assets.get("t90m_proryv");

		// 1) T-72B3 vertical_drive (ModuleKind.TURRET_DRIVE) responds to FLAG_TURRET_RING_DISABLED.
		ProjectedHologram t72RingDisabled = VehicleHologramRenderer.project(
			t72.spec(), t72.geo(), 0.0f, 0.0f, List.of(),
			Sector0Flags.FLAG_TURRET_RING_DISABLED, 0b1011, 84, 84
		);
		int vDriveFill = firstGroupFill(t72RingDisabled.moduleQuads(), "vertical_drive");
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false), vDriveFill,
			"vertical_drive (TURRET_DRIVE) must show destroyed when FLAG_TURRET_RING_DISABLED is set");

		// 2) T-72B3 radiator (ModuleKind.ENGINE) must NOT show dead engine knockout when main engine is disabled,
		//    and must show LIGHT_DAMAGE yellow when radiator itself is hit while main engine stays undamaged.
		ProjectedHologram t72EngineKo = VehicleHologramRenderer.project(
			t72.spec(), t72.geo(), 0.0f, 0.0f, List.of(),
			Sector0Flags.FLAG_ENGINE_DISABLED, 0b1011, 84, 84
		);
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
			firstGroupFill(t72EngineKo.moduleQuads(), "engine"));
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.UNDAMAGED, false),
			firstGroupFill(t72EngineKo.moduleQuads(), "radiator"),
			"intact radiator must not turn red just because main engine is disabled");

		Map<String, ModuleVisualState> liveStatesEngineKo = Sector0HudRenderer.buildLiveModuleVisualStates(
			t72.spec(), List.of(), Sector0Flags.FLAG_ENGINE_DISABLED, 0b1011
		);
		assertEquals(DamageVisualTier.DESTROYED, liveStatesEngineKo.get("engine").tier());
		assertEquals(DamageVisualTier.INTACT, liveStatesEngineKo.get("radiator").tier(),
			"live 3D HUD PiP must not mark intact radiator as DESTROYED when FLAG_ENGINE_DISABLED is set");

		ProjectedHologram t72RadHit = VehicleHologramRenderer.project(
			t72.spec(), t72.geo(), 0.0f, 0.0f,
			List.of(
				new ModuleStatusEntry("engine", 1.0f, false),
				new ModuleStatusEntry("radiator", 0.65f, false)
			),
			0, 0b1011, 84, 84
		);
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.UNDAMAGED, false),
			firstGroupFill(t72RadHit.moduleQuads(), "engine"));
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.LIGHT_DAMAGE, false),
			firstGroupFill(t72RadHit.moduleQuads(), "radiator"));

		// Even if destroyed radiator sets FLAG_ENGINE_DISABLED, explicit alive main engine stays undamaged.
		ProjectedHologram t72RadKoEngineAlive = VehicleHologramRenderer.project(
			t72.spec(), t72.geo(), 0.0f, 0.0f,
			List.of(
				new ModuleStatusEntry("engine", 1.0f, false),
				new ModuleStatusEntry("radiator", 0.0f, true)
			),
			Sector0Flags.FLAG_ENGINE_DISABLED, 0b1011, 84, 84
		);
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.UNDAMAGED, false),
			firstGroupFill(t72RadKoEngineAlive.moduleQuads(), "engine"));
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
			firstGroupFill(t72RadKoEngineAlive.moduleQuads(), "radiator"));

		// 3) Blowout venting only destroys blowoutPanel=true racks (never hull racks or hardcoded IDs).
		ProjectedHologram t90Blowout = VehicleHologramRenderer.project(
			t90.spec(), t90.geo(), 0.0f, 0.0f, List.of(),
			Sector0Flags.FLAG_BLOWOUT_VENTING, 0b1011, 84, 84
		);
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
			firstGroupFill(t90Blowout.moduleQuads(), "bustle_ammo"));
		assertEquals(VehicleHologramRenderer.moduleFillColor(HealthTier.UNDAMAGED, false),
			firstGroupFill(t90Blowout.moduleQuads(), "hull_carousel_ammo"));
		assertEquals(HealthTier.DESTROYED, VehicleHologramRenderer.resolveModuleTier(
			"custom_ready_rack", ModuleKind.AMMO_RACK, true, Map.of(), Sector0Flags.FLAG_BLOWOUT_VENTING, 0b1111));
		assertEquals(HealthTier.UNDAMAGED, VehicleHologramRenderer.resolveModuleTier(
			"custom_ready_rack", ModuleKind.AMMO_RACK, false, Map.of(), Sector0Flags.FLAG_BLOWOUT_VENTING, 0b1111));

		// 4) 3D X-Ray dual hull racks (T-72B3: 22 + 17 = 39; T-55AM: 18 + 24 = 42) scale cleanly in [0, 1] without overflow.
		var t72Carousel = t72.spec().findModule("hull_carousel_ammo").orElseThrow();
		var t72Reserve = t72.spec().findModule("hull_reserve_ammo").orElseThrow();
		assertEquals(19.0f / 39.0f, VehicleXRay3DMeshBuilder.resolveAmmoFillRatio(t72.spec(), t72Carousel, 0, 19), 1e-4f);
		assertEquals(19.0f / 39.0f, VehicleXRay3DMeshBuilder.resolveAmmoFillRatio(t72.spec(), t72Reserve, 0, 19), 1e-4f);
		assertEquals(1.0f, VehicleXRay3DMeshBuilder.resolveAmmoFillRatio(t72.spec(), t72Reserve, 0, 39), 1e-4f);

		RigPose t72Pose = new RigPose(0f, 0f, 0f, 0f, new float[6], new float[6], 0f, 0f, false);
		Map<String, Matrix4f> t72Bones = VehicleRigSolver.solveHullLocalBones(t72.geo(), t72.spec(), t72Pose);
		List<InternalBox> t72Full = VehicleXRay3DMeshBuilder.buildInternalModules(t72.spec(), t72Bones, Map.of(), 0, 39, false);
		List<InternalBox> t72Half = VehicleXRay3DMeshBuilder.buildInternalModules(t72.spec(), t72Bones, Map.of(), 0, 19, false);
		long reserveFull = t72Full.stream().filter(b -> "hull_reserve_ammo".equals(b.moduleId())).count();
		long reserveHalf = t72Half.stream().filter(b -> "hull_reserve_ammo".equals(b.moduleId())).count();
		assertTrue(reserveHalf < reserveFull,
			"T-72B3 hull_reserve_ammo at 19/39 total hull rounds must visibly deplete (full=" + reserveFull + " half=" + reserveHalf + ")");

		RigPose t55Pose = new RigPose(0f, 0f, 0f, 0f, new float[5], new float[5], 0f, 0f, false);
		Map<String, Matrix4f> t55Bones = VehicleRigSolver.solveHullLocalBones(t55.geo(), t55.spec(), t55Pose);
		List<InternalBox> t55Full = VehicleXRay3DMeshBuilder.buildInternalModules(t55.spec(), t55Bones, Map.of(), 0, 42, false);
		List<InternalBox> t55Half = VehicleXRay3DMeshBuilder.buildInternalModules(t55.spec(), t55Bones, Map.of(), 0, 21, false);
		long t55FrontFull = t55Full.stream().filter(b -> "hull_front_ammo".equals(b.moduleId())).count();
		long t55FrontHalf = t55Half.stream().filter(b -> "hull_front_ammo".equals(b.moduleId())).count();
		assertTrue(t55FrontHalf < t55FrontFull,
			"T-55AM hull_front_ammo at 21/42 total hull rounds must visibly deplete (full=" + t55FrontFull + " half=" + t55FrontHalf + ")");

		// 5) Neutral HUD labels, RCWS caliber headers, and non-Abrams shell tags.
		VehicleAssets leo = assets.get("leopard_2a7v");
		assertEquals("НСВТ 12.7", Sector0HudRenderer.compactRcwsLabel(t72.spec().findWeapon("cupola_nsvt").orElseThrow()));
		assertEquals("ДШК 12.7", Sector0HudRenderer.compactRcwsLabel(t55.spec().findWeapon("cupola_dshkm").orElseThrow()));
		assertEquals("КОРД 12.7", Sector0HudRenderer.compactRcwsLabel(t90.spec().findWeapon("rcws_kord").orElseThrow()));
		assertEquals("12.7", Sector0HudRenderer.formatRcwsCaliberHeader(t72.spec(), t72.spec().findWeapon("cupola_nsvt").orElseThrow()));
		assertEquals("7.62", Sector0HudRenderer.formatRcwsCaliberHeader(leo.spec(), leo.spec().findWeapon("coax_mg3a1").orElseThrow()));

		assertEquals("ОБПС", Sector0HudRenderer.compactAmmoTag(t90.spec(), "3bm60_apfsds"));
		assertEquals("КС", Sector0HudRenderer.compactAmmoTag(t90.spec(), "3bk29m_heat"));
		assertEquals("ОБПС", Sector0HudRenderer.compactAmmoTag(leo.spec(), "dm63a1_apfsds"));
		assertEquals("КМ", Sector0HudRenderer.compactAmmoTag(t55.spec(), "br412d_aphe"));
		assertEquals("ОФ", Sector0HudRenderer.compactAmmoTag(t55.spec(), "of412_he"));
		// Cross-tank Hit-Cam (target spec does not own shooter's shellId) still formats cleanly without Abrams fallback!
		assertEquals("ОБПС", Sector0HudRenderer.compactAmmoTag(null, "3bm60_apfsds"));
		assertEquals("ОБПС", Sector0HudRenderer.compactAmmoTag(null, "dm63a1_apfsds"));
		assertEquals("КМ", Sector0HudRenderer.compactAmmoTag(null, "br412d_aphe"));
		assertEquals("ОФ", Sector0HudRenderer.compactAmmoTag(null, "of412_he"));
		assertEquals("КС", Sector0HudRenderer.compactAmmoTag(null, "3bk29m_heat"));
		assertEquals("12.7", Sector0HudRenderer.compactAmmoTag(null, "127x108_b32"));
		assertEquals("СНАРЯД", Sector0HudRenderer.compactAmmoTag(null, ""));

		// Commander sight 1st-person optics header uses neutral "КОМ. " (never Abrams-specific "CITV ").
		var optics = new com.sector0.client.input.OpticsState();
		optics.setFirstPersonOptics(true);
		var kalina = t90.spec().findOptic("commander_kalina").orElseThrow();
		var dummyState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			1, 10, new double[] {0, 64, 0}, new float[3], 0f, 0f, 0f, 0f, 0f, 0f, 0f,
			(byte) 0, 800f, new float[6], new float[6], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 10, 22, 8, 2, 0b1011, List.of(),
			0, new int[0], new int[0], new int[0], new float[0], 0, 0.0f, Optional.empty()
		);
		String kalinaHdr = Sector0HudRenderer.buildOpticsHeaderText(optics, kalina, dummyState);
		assertTrue(kalinaHdr.startsWith("КОМ. "), "expected neutral КОМ. prefix for Kalina, got: " + kalinaHdr);
		assertFalse(kalinaHdr.contains("CITV"));
	}

	@ParameterizedTest
	@CsvSource({
		"m1a2_sepv3_abrams, 7, 36, 6",
		"t90m_proryv,       6, 10, 22",
		"leopard_2a7v,      7, 15, 27",
		"t72b3,             6, 0,  39",
		"t55am,             5, 0,  42"
	})
	void projects2DHologramAnd3DXRayInternalsCleanlyAcrossAllFiveTanks(
		String specId, int wheelCount, int bustleAmmo, int hullAmmo
	) {
		VehicleAssets va = new VehicleAssetRegistry().get(specId);
		int w = VehicleHologramRenderer.DEFAULT_WIDTH;
		int h = VehicleHologramRenderer.DEFAULT_HEIGHT;
		ProjectedHologram holo = VehicleHologramRenderer.project(
			va.spec(), va.geo(), 0.7f, 0.0f, List.of(), 0, 0b1111, w, h
		);
		assertAllQuadsInBounds(holo, w, h);
		assertFalse(holo.moduleQuads().isEmpty());

		RigPose pose = new RigPose(0.5f, 0.0f, 0.0f, 0.0f, new float[wheelCount], new float[wheelCount], 0f, 0f, false);
		Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(va.geo(), va.spec(), pose);
		List<InternalBox> boxes = VehicleXRay3DMeshBuilder.buildInternalModules(va.spec(), bones, Map.of(), bustleAmmo, hullAmmo, false);
		assertTrue(boxes.stream().anyMatch(b -> b.kind() == ModuleKind.AMMO_RACK), "missing 3D ammo rack on " + specId);
		assertTrue(boxes.stream().anyMatch(b -> b.kind() == ModuleKind.CANNON_BARREL), "missing 3D barrel on " + specId);
		assertTrue(boxes.stream().anyMatch(b -> b.kind() == ModuleKind.OPTICS), "missing 3D optics on " + specId);
	}

	private static void assertNoOverlapsAndInScreen(String label, HudLayout layout, int w, int h) {
		List<HudRect> rects = layout.activeRects();
		List<HudOverlap> overlaps = QaTelemetryCollector.findOverlaps(rects);
		assertTrue(overlaps.isEmpty(), label + " had HUD overlaps: " + overlaps + " rects=" + rects);
		for (HudRect r : rects) {
			assertTrue(r.x() >= 0 && r.x() + r.w() <= w, label + " rect X out of screen: " + r);
			assertTrue(r.y() >= 0 && r.y() + r.h() <= h, label + " rect Y out of screen: " + r);
		}
	}

	private static void assertAllQuadsInBounds(ProjectedHologram holo, int w, int h) {
		for (List<ProjectedQuad> list : List.of(
			holo.trackQuads(), holo.hullQuads(), holo.moduleQuads(), holo.turretQuads(), holo.barrelQuads()
		)) {
			for (ProjectedQuad q : list) {
				assertPointInBounds(q.x0(), q.y0(), w, h);
				assertPointInBounds(q.x1(), q.y1(), w, h);
				assertPointInBounds(q.x2(), q.y2(), w, h);
				assertPointInBounds(q.x3(), q.y3(), w, h);
			}
		}
	}

	private static void assertPointInBounds(float x, float y, int w, int h) {
		assertTrue(x >= 0.0f && x <= w, "hologram x out of [0.." + w + "]: " + x);
		assertTrue(y >= 0.0f && y <= h, "hologram y out of [0.." + h + "]: " + y);
	}

	private static float[] groupAverageCenter(List<ProjectedQuad> quads, String groupId) {
		float sx = 0.0f;
		float sy = 0.0f;
		int count = 0;
		for (ProjectedQuad q : quads) {
			if (groupId.equals(q.groupId())) {
				sx += q.centerX();
				sy += q.centerY();
				count++;
			}
		}
		assertTrue(count > 0, "Expected projected quads for group `" + groupId + "`");
		return new float[] {sx / count, sy / count};
	}

	@Test
	void warThunderPenetrationPreviewAndGeoDecoCountMatchServerBallistics() {
		VehicleAssetRegistry registry = new VehicleAssetRegistry();
		VehicleAssets abrams = registry.get("m1a2_sepv3_abrams");
		assertEquals(61, abrams.geo().decoCubes().size(),
			"Java GeoModelLoader must classify exact same 61 breakable deco cubes as Rust sector0_data");

		var m830a1 = abrams.spec().findShell("m830a1").orElseThrow();
		var m908he = abrams.spec().findShell("m908_he").orElseThrow();
		var intactTarget = ArmorPenetrationPreview.TargetSnapshot.fromPose(
			abrams.spec(), abrams.geo(),
			new double[] {0.0, 0.0, 0.0}, new org.joml.Quaternionf(),
			0.0f, 0.0f, 0.0f, 0.0f, false, 0
		);

		// 1) M830A1 on front cheek (962 mm CE) -> RED; on turret side (319 mm CE) -> GREEN!
		var heatFront = ArmorPenetrationPreview.evaluateAimRay(
			-1.04, 2.11, -10.0, 0.0f, 0.0f, 1.0f, 100.0, m830a1, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.RED, heatFront.verdict());

		var heatSide = ArmorPenetrationPreview.evaluateAimRay(
			-10.0, 2.0, -0.1, 1.0f, 0.0f, 0.0f, 100.0, m830a1, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.GREEN, heatSide.verdict());

		// 2) M830A1 on intact front ERA skirt -> RED; once that ERA bit is depleted -> GREEN!
		var heatEraIntact = ArmorPenetrationPreview.evaluateAimRay(
			-10.0, 0.98, -1.5, 1.0f, 0.0f, 0.0f, 100.0, m830a1, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.RED, heatEraIntact.verdict());

		var depletedTarget = ArmorPenetrationPreview.TargetSnapshot.fromPose(
			abrams.spec(), abrams.geo(),
			new double[] {0.0, 0.0, 0.0}, new org.joml.Quaternionf(),
			0.0f, 0.0f, 0.0f, 0.0f, false, 0b111111
		);
		var heatEraDepleted = ArmorPenetrationPreview.evaluateAimRay(
			-10.0, 0.98, -1.5, 1.0f, 0.0f, 0.0f, 100.0, m830a1, List.of(depletedTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.GREEN, heatEraDepleted.verdict());

		// 3) M908 HE on mid front cheek -> RED; on gunner optics atop 45 mm roof -> GREEN!
		var heFront = ArmorPenetrationPreview.evaluateAimRay(
			-1.04, 2.11, -10.0, 0.0f, 0.0f, 1.0f, 100.0, m908he, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.RED, heFront.verdict());

		var heOptics = ArmorPenetrationPreview.evaluateAimRay(
			0.75, 2.47, -10.0, 0.0f, 0.0f, 1.0f, 100.0, m908he, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.GREEN, heOptics.verdict());

		// 4) Miss into open sky -> NONE!
		var miss = ArmorPenetrationPreview.evaluateAimRay(
			0.0, 15.0, -10.0, 0.0f, 0.0f, 1.0f, 100.0, m830a1, List.of(intactTarget)
		);
		assertEquals(ArmorPenetrationPreview.PenVerdict.NONE, miss.verdict());
	}

	@Test
	void formatsModeAQuadrantTelemetryExtFlagsBannersSpotPillAndZeroOverlapLayout() {
		VehicleAssetRegistry assets = new VehicleAssetRegistry();
		VehicleAssets pzh = assets.get("pzh_2000");
		VehicleAssets msta = assets.get("msta_s_2s19m2");
		VehicleAssets grad = assets.get("bm21_grad");
		VehicleAssets himars = assets.get("m142_himars");

		// 1) PzH 2000: NATO 6400 mils, charge/arc/MRSI, FCC_DISABLED banner, DeployKind.NONE -> no deploy prompt.
		var pzhState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			1, 10, new double[] {0, 64, 0}, new float[3],
			0.0f, 0.0f, 0.0f,
			(float) Math.toRadians(-45.0), (float) Math.toRadians(32.5), 0f, 0f,
			(byte) 0, 900f, new float[7], new float[7], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 0, 60, 8, 2, 0b1111, List.of(),
			0, new int[] {40, 12, 8}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L, Sector0Flags.EXT_FLAG_FCC_DISABLED | Sector0Flags.EXT_FLAG_MRSI_ACTIVE, 0.0f, 0.0f, 0.0f, 1, 0
		);
		var pzhQuad = Sector0HudRenderer.buildQuadrantHudInfo(pzh.spec(), pzhState, 1, 1, 1);
		assertEquals(45.0f, pzhQuad.azimuthDeg(), 0.2f);
		assertEquals(800, pzhQuad.azimuthMils(), 2);
		assertEquals(32.5f, pzhQuad.elevationDeg(), 0.2f);
		assertTrue(pzhQuad.modeTag().contains("З2"), "expected З2 tag, got " + pzhQuad.modeTag());
		assertTrue(pzhQuad.modeTag().contains("ВЫС"), "expected ВЫС arc tag, got " + pzhQuad.modeTag());
		assertTrue(pzhQuad.modeTag().contains("MRSI"), "expected MRSI tag, got " + pzhQuad.modeTag());
		assertEquals("", pzhQuad.deployLabel(), "PzH 2000 (DeployKind.NONE) should omit deploy label");
		assertTrue(pzhQuad.warningChips().contains("СУО ПОВР."));
		assertTrue(pzhQuad.showMapHint());

		// Active-charge LRF velocity uses active propellant charge instead of full-charge muzzleVelocityMps.
		var pzhHe = pzh.spec().findShell("l15a2_155_he").orElseThrow();
		assertFalse(pzhHe.propellantCharges().isEmpty());
		float charge0Vel = pzhHe.propellantCharges().get(0).muzzleVelocityMps();
		float charge1Vel = pzhHe.propellantCharges().get(1).muzzleVelocityMps();
		assertEquals(
			charge1Vel,
			Sector0HudRenderer.resolveEffectiveMuzzleVelocity(pzhHe, pzhState, com.sector0.client.input.VehicleInputController.CHARGE_AUTO),
			1e-3f,
			"AUTO LRF tick velocity must follow curr.activeChargeIndex()"
		);
		assertEquals(
			charge0Vel,
			Sector0HudRenderer.resolveEffectiveMuzzleVelocity(pzhHe, pzhState, 0),
			1e-3f,
			"Manual charge override must follow selected propellant charge"
		);

		// 2) Msta-S: RU 6000 mils, deploying progress + deployed state.
		var mstaDeploying = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			2, 11, new double[] {0, 64, 0}, new float[3],
			0.0f, 0.0f, 0.0f,
			(float) Math.toRadians(-90.0), (float) Math.toRadians(15.0), 0f, 0f,
			(byte) 0, 900f, new float[6], new float[6], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 0, 50, 6, 2, 0b1111, List.of(),
			0, new int[] {32, 10, 8}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L, Sector0Flags.EXT_FLAG_DEPLOYING, 0.65f, 0.0f, 0.0f, 2, 0
		);
		var mstaQuad = Sector0HudRenderer.buildQuadrantHudInfo(msta.spec(), mstaDeploying, 0xFF, 0, 1);
		assertEquals(90.0f, mstaQuad.azimuthDeg(), 0.2f);
		assertEquals(1500, mstaQuad.azimuthMils(), 2, "RU vehicles must format 6000-mil compass");
		assertTrue(mstaQuad.deployLabel().contains("РАЗВЁРТ. 65%"), "got " + mstaQuad.deployLabel());
		assertTrue(mstaQuad.showDeployBar());
		assertTrue(mstaQuad.modeTag().contains("АВТО(З3)"), "got " + mstaQuad.modeTag());

		// 3) BM-21 Grad: CAB_HAZARD + POD_DISABLED + POD_RELOADING + ЗАЛП ×12.
		var gradState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			3, 12, new double[] {0, 64, 0}, new float[3],
			0.0f, 0.0f, 0.0f, 0.0f, (float) Math.toRadians(8.0), 0f, 0f,
			(byte) 0, 900f, new float[0], new float[0], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 0, 40, 0, 2, 0b1011, List.of(),
			0, new int[] {40}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L,
			Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_CAB_HAZARD
				| Sector0Flags.EXT_FLAG_POD_RELOADING | Sector0Flags.EXT_FLAG_POD_DISABLED,
			1.0f, 0.0f, 0.42f, 0, 0
		);
		var gradQuad = Sector0HudRenderer.buildQuadrantHudInfo(grad.spec(), gradState, 0xFF, 0, 12);
		assertEquals("НА ОПОРАХ", gradQuad.deployLabel());
		assertEquals("ПЕРЕЗАР. 42%", gradQuad.podReloadLabel());
		assertTrue(gradQuad.showPodReloadBar());
		assertTrue(gradQuad.modeTag().contains("ЗАЛП \u00D712"), "expected ЗАЛП ×12, got " + gradQuad.modeTag());
		assertTrue(gradQuad.warningChips().contains("ЗОНА КАБИНЫ"));
		assertTrue(gradQuad.warningChips().contains("ПАКЕТ ПОВР."));
		assertEquals("ЗОНА КАБИНЫ", gradQuad.primaryWarning());

		// 4) HIMARS: hides misleading SALVO x1 label, shows passive replenishment progress when podReloadProgress > 0.01.
		var himarsState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			4, 13, new double[] {0, 64, 0}, new float[3],
			0.0f, 0.0f, 0.0f, 0.0f, (float) Math.toRadians(10.0), 0f, 0f,
			(byte) 0, 900f, new float[0], new float[0], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 0, 6, 0, 2, 0b1011, List.of(),
			0, new int[] {6}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L, Sector0Flags.EXT_FLAG_CAB_HAZARD | Sector0Flags.EXT_FLAG_FCC_DISABLED, 0.0f, 0.0f, 0.37f, 0, 6
		);
		var himarsQuad = Sector0HudRenderer.buildQuadrantHudInfo(himars.spec(), himarsState, 0xFF, 1, 1);
		assertEquals("", himarsQuad.modeTag(), "HIMARS must hide misleading SALVO x1 label when idle");
		assertEquals("ПОПОЛН. 37%", himarsQuad.podReloadLabel());
		assertTrue(himarsQuad.showPodReloadBar());
		assertTrue(himarsQuad.warningChips().contains("ЗОНА КАБИНЫ"));
		assertTrue(himarsQuad.warningChips().contains("СУО ПОВР."));

		var himarsFiringState = new com.sector0.client.protocol.Sector0Messages.VehicleState(
			4, 14, new double[] {0, 64, 0}, new float[3],
			0.0f, 0.0f, 0.0f, 0.0f, (float) Math.toRadians(40.0), 0f, 0f,
			(byte) 0, 900f, new float[0], new float[0], 0f, 0f, 0f, 0f, new float[1],
			Optional.empty(), 1.0f, Optional.empty(), 0, 0, 0, 4, 0, 2, 0b1011, List.of(),
			0, new int[] {4}, new int[0], new int[0], new float[0], 0, 0f, Optional.empty(),
			0L, Sector0Flags.EXT_FLAG_DEPLOYED | Sector0Flags.EXT_FLAG_SALVO_ACTIVE, 1.0f, 0.0f, 0.0f, 0, 3
		);
		var himarsFiringQuad = Sector0HudRenderer.buildQuadrantHudInfo(himars.spec(), himarsFiringState, 0xFF, 1, 1);
		assertEquals("ОГОНЬ \u00D73", himarsFiringQuad.modeTag());
		assertEquals("[O] БК", himarsFiringQuad.podReloadLabel());
		assertFalse(himarsFiringQuad.showPodReloadBar());

		// 5) Spot cooldown & feedback pill states.
		assertFalse(Sector0HudRenderer.buildSpotHudState(null, 0.0f, 99.0f).visible());
		var hitFeedback = new com.sector0.client.protocol.Sector0Messages.SpotFeedback(true, 5.0f, Optional.of(5), Optional.empty());
		var spotted = Sector0HudRenderer.buildSpotHudState(hitFeedback, 4.2f, 0.8f);
		assertTrue(spotted.visible());
		assertEquals("[X] ЦЕЛЬ ОТМЕЧЕНА", spotted.text());

		var missFeedback = new com.sector0.client.protocol.Sector0Messages.SpotFeedback(false, 5.0f, Optional.empty(), Optional.empty());
		var missed = Sector0HudRenderer.buildSpotHudState(missFeedback, 4.4f, 0.6f);
		assertTrue(missed.visible());
		assertEquals("[X] НЕТ ЦЕЛИ", missed.text());

		var cooling = Sector0HudRenderer.buildSpotHudState(hitFeedback, 3.4f, 2.5f);
		assertTrue(cooling.visible());
		assertEquals("ОТМЕТКА 3.4с", cooling.text());

		// 6) Three new ReticleStyles resolve distinct daytime colors.
		int natoArtCol = Sector0HudRenderer.resolveReticleColor(com.sector0.client.model.VehicleSpec.ReticleStyle.NATO_ARTILLERY, false, false);
		int ruArtCol = Sector0HudRenderer.resolveReticleColor(com.sector0.client.model.VehicleSpec.ReticleStyle.RU_ARTILLERY, false, false);
		int mlrsCol = Sector0HudRenderer.resolveReticleColor(com.sector0.client.model.VehicleSpec.ReticleStyle.MLRS_QUADRANT, false, false);
		assertNotEquals(natoArtCol, ruArtCol);
		assertNotEquals(ruArtCol, mlrsCol);

		// 7) Zero HUD overlaps across all 9 resolutions when BOTH quadrant strip and spot pill are active!
		int[][] viewports = {
			{427, 240}, {480, 270}, {640, 360}, {853, 360}, {960, 540},
			{1280, 540}, {1280, 720}, {1920, 1080}, {2560, 1080}
		};
		for (int[] vp : viewports) {
			HudLayout seated3p = Sector0HudRenderer.computeLayout(
				vp[0], vp[1], true, false, 0, true, true, false, 0, true, true, 78
			);
			assertNoOverlapsAndInScreen("artillery-3p " + vp[0] + "x" + vp[1], seated3p, vp[0], vp[1]);
			assertNotNull(seated3p.quadrant());
			assertNotNull(seated3p.spotPill());

			HudLayout seated1p = Sector0HudRenderer.computeLayout(
				vp[0], vp[1], true, true, 168, true, true, false, 0, true, true, 102
			);
			assertNoOverlapsAndInScreen("artillery-1p " + vp[0] + "x" + vp[1], seated1p, vp[0], vp[1]);
			assertNotNull(seated1p.quadrant());
			assertNotNull(seated1p.spotPill());

			HudLayout onFoot = Sector0HudRenderer.computeLayout(
				vp[0], vp[1], false, false, 0, true, true, true, 148, false, true, 102
			);
			assertNoOverlapsAndInScreen("spot-onfoot " + vp[0] + "x" + vp[1], onFoot, vp[0], vp[1]);
			assertNotNull(onFoot.spotPill());
		}

		// 7b) Handheld radio HUD badge stays strictly clear of MLRS quadrant, weaponBar, and xray even at 480x270 / 427x240.
		for (int[] vp : new int[][] {{427, 240}, {480, 270}, {640, 360}, {1280, 720}}) {
			HudLayout mlrsLayout = Sector0HudRenderer.computeLayout(
				vp[0], vp[1], true, false, 0, true, true, false, 0, true, true, 78
			);
			for (int freqTextW : new int[] {24, 36}) { // "88.0" and "107.25"
				HudRect badge = Sector0HudRenderer.computeHandheldRadioBadgeRect(mlrsLayout, vp[0], vp[1], freqTextW);
				assertTrue(badge.x() >= 0 && badge.x() + badge.w() <= vp[0], "badge X out of bounds at " + vp[0] + "x" + vp[1]);
				assertTrue(badge.y() >= 0 && badge.y() + badge.h() <= vp[1], "badge Y out of bounds at " + vp[0] + "x" + vp[1]);
				var withBadge = new java.util.ArrayList<>(mlrsLayout.activeRects());
				withBadge.add(badge);
				List<HudOverlap> badgeOverlaps = QaTelemetryCollector.findOverlaps(withBadge);
				assertTrue(
					badgeOverlaps.isEmpty(),
					"radio_badge overlaps HUD at " + vp[0] + "x" + vp[1] + " freqW=" + freqTextW
						+ ": " + badgeOverlaps + " badge=" + badge + " rects=" + mlrsLayout.activeRects()
				);
			}
		}

		// 8) Keybind & item localization JSONs are valid UTF-8 without BOM and define all expected keys identically across locales.
		List<String> expectedLangKeys = List.of(
			"key.category.sector0.vehicle",
			"key.category.sector0.uav",
			"key.sector0.enter_exit", "key.sector0.seat_prev", "key.sector0.seat_next",
			"key.sector0.lrf", "key.sector0.smoke", "key.sector0.fpe",
			"key.sector0.headlights", "key.sector0.stabilizer", "key.sector0.zoom",
			"key.sector0.sensor", "key.sector0.brake", "key.sector0.free_look",
			"key.sector0.repair", "key.sector0.ess", "key.sector0.hunter_killer",
			"key.sector0.ir_spotlight", "key.sector0.shaders_menu", "key.sector0.artillery_map",
			"key.sector0.deploy_toggle", "key.sector0.pod_reload", "key.sector0.spot_target",
			"key.sector0.indirect_charge", "key.sector0.indirect_arc", "key.sector0.cab_doors",
			"key.sector0.radio_ptt", "key.sector0.ew_toggle",
			"key.sector0.uav_tablet", "key.sector0.uav_camera_feed", "key.sector0.uav_prev",
			"key.sector0.uav_next", "key.sector0.uav_payload_drop", "key.sector0.medical_inspect",
			"item.sector0.tactical_radio", "item.sector0.ew_jammer_dome",
			"item.sector0.uav_tablet", "item.sector0.fpv_controller",
			"item.sector0.fpv_goggles", "item.sector0.mavic_rc",
			"item.sector0.m67_frag_grenade", "item.sector0.f1_frag_grenade",
			"item.sector0.rq20_puma", "item.sector0.fpv_quad_10", "item.sector0.mavic_3t",
			"item.sector0.shahed_136", "item.sector0.lancet_3",
			"item.sector0.shahed_launcher_rail", "item.sector0.lancet_3_catapult",
			"item.sector0.pg7vl_warhead", "item.sector0.og7v_warhead",
			"item.sector0.fiber_spool_module", "item.sector0.vog_17_drop",
			"item.sector0.hedp_drop_mun", "item.sector0.uav_battery",
			"item.sector0.field_plaster", "item.sector0.aseptic_bandage",
			"item.sector0.tourniquet_cat", "item.sector0.alu_splint",
			"item.sector0.ifak_medkit", "item.sector0.cms_kit",
			"item.sector0.analgin_blister", "item.sector0.charcoal_blister",
			"item.sector0.adrenaline_syringe", "item.sector0.morphine_syringe",
			"item.sector0.canteen_water", "item.sector0.water_bottle",
			"item.sector0.mre_ration", "item.sector0.tushonka_can",
			"item.sector0.ration_bar", "item.sector0.energy_drink",
			"itemGroup.sector0.equipment",
			"itemGroup.sector0.weapons",
			"itemGroup.sector0.medical",
			"key.category.sector0.weapons",
			"key.sector0.prone", "key.sector0.reload", "key.sector0.fire_mode",
			"key.sector0.tactical_toggle", "key.sector0.infantry_nvg", "key.sector0.mag_check",
			"key.sector0.customize_weapon", "key.sector0.hold_breath",
			"item.sector0.ak12_2023", "item.sector0.m4a1_block2"
		);
		java.util.Map<String, java.util.Set<String>> keysByLocale = new java.util.LinkedHashMap<>();
		for (String locale : List.of("ru_ru", "en_us")) {
			try (var in = getClass().getResourceAsStream("/assets/sector0/lang/" + locale + ".json")) {
				assertNotNull(in, "Missing lang file: " + locale + ".json");
				byte[] raw = in.readAllBytes();
				assertFalse(
					raw.length >= 3 && (raw[0] & 0xFF) == 0xEF && (raw[1] & 0xFF) == 0xBB && (raw[2] & 0xFF) == 0xBF,
					locale + ".json must be UTF-8 without BOM"
				);
				var obj = com.google.gson.JsonParser.parseString(
					new String(raw, java.nio.charset.StandardCharsets.UTF_8)
				).getAsJsonObject();
				for (String key : expectedLangKeys) {
					assertTrue(obj.has(key) && !obj.get(key).getAsString().isBlank(),
						locale + ".json missing translation for " + key);
				}
				assertTrue(obj.size() >= expectedLangKeys.size(),
					locale + ".json expected at least " + expectedLangKeys.size() + " keys, got " + obj.size());
				keysByLocale.put(locale, obj.keySet());
			} catch (java.io.IOException e) {
				throw new AssertionError("Failed to read lang/" + locale + ".json", e);
			}
		}
		assertEquals(keysByLocale.get("en_us"), keysByLocale.get("ru_ru"),
			"ru_ru.json and en_us.json must contain identical translation key sets");
	}

	@ParameterizedTest
	@CsvSource({
		"pzh_2000,      7, 0, 60, false",
		"msta_s_2s19m2, 6, 0, 50, false",
		"bm21_grad,     0, 0, 40, true",
		"m142_himars,   0, 0,  6, true"
	})
	void projects2DHologramAnd3DXRayPipCleanlyAcrossAllFourArtilleryAndMlrsVehicles(
		String specId, int trackWheelCount, int bustleAmmo, int hullAmmo, boolean wheeled
	) {
		VehicleAssets va = new VehicleAssetRegistry().get(specId);
		int w = VehicleHologramRenderer.DEFAULT_WIDTH;
		int h = VehicleHologramRenderer.DEFAULT_HEIGHT;

		// 1) 2D Hologram across all 4 cardinal yaw angles stays strictly in bounds with zero NPE.
		for (int deg : new int[] {0, 90, 180, 270}) {
			ProjectedHologram holo = VehicleHologramRenderer.project(
				va.spec(), va.geo(), (float) Math.toRadians(deg), 0.25f,
				List.of(), 0, Sector0Flags.EXT_FLAG_DEPLOYED, 0b1111, w, h
			);
			assertAllQuadsInBounds(holo, w, h);
			assertFalse(holo.hullQuads().isEmpty());
			assertFalse(holo.moduleQuads().isEmpty());
			if (wheeled) {
				assertEquals(6, holo.trackQuads().size(), "6x6 wheeled hologram must draw 6 individual tires on " + specId);
			} else {
				assertEquals(2, holo.trackQuads().size(), "tracked SPG hologram must draw 2 tracks on " + specId);
			}
		}

		// 2) Damage response for WheelTire / RocketPod / StabilizerJack / FireControlComputer in 2D hologram & 3D PiP!
		List<ModuleStatusEntry> damaged = wheeled
			? List.of(
				new ModuleStatusEntry("wheel_tire_fl", 0.65f, false),
				new ModuleStatusEntry("wheel_tire_rr", 0.0f, true),
				new ModuleStatusEntry("rocket_pod_main", 0.35f, false),
				new ModuleStatusEntry("outrigger_jacks", 0.0f, true),
				new ModuleStatusEntry("fire_control_computer", 0.0f, true)
			)
			: List.of(
				new ModuleStatusEntry("fire_control_computer", 0.0f, true)
			);
		int extFlags = wheeled
			? (Sector0Flags.EXT_FLAG_POD_DISABLED | Sector0Flags.EXT_FLAG_JACK_DISABLED | Sector0Flags.EXT_FLAG_FCC_DISABLED)
			: (Sector0Flags.EXT_FLAG_FCC_DISABLED | Sector0Flags.EXT_FLAG_JACK_DISABLED);

		ProjectedHologram dmgHolo = VehicleHologramRenderer.project(
			va.spec(), va.geo(), 0.0f, 0.0f, damaged, 0, extFlags, 0b1111, w, h
		);
		assertAllQuadsInBounds(dmgHolo, w, h);
		assertEquals(
			VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
			firstGroupFill(dmgHolo.moduleQuads(), "fire_control_computer"),
			"FCC must display DESTROYED when EXT_FLAG_FCC_DISABLED is set on " + specId
		);
		if (wheeled) {
			int flFill = firstGroupFill(dmgHolo.trackQuads(), "wheel_tire_fl");
			int frFill = firstGroupFill(dmgHolo.trackQuads(), "wheel_tire_fr");
			int rrFill = firstGroupFill(dmgHolo.trackQuads(), "wheel_tire_rr");
			assertNotEquals(frFill, flFill, "damaged front-left tire must differ from intact front-right tire");
			assertNotEquals(flFill, rrFill, "destroyed rear-right tire must differ from lightly damaged front-left tire");
			assertEquals(
				VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
				firstGroupFill(dmgHolo.moduleQuads(), "rocket_pod_main"),
				"ROCKET_POD must show DESTROYED when EXT_FLAG_POD_DISABLED is set"
			);
			assertEquals(
				VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
				firstGroupFill(dmgHolo.moduleQuads(), "outrigger_jacks"),
				"STABILIZER_JACK must show DESTROYED when EXT_FLAG_JACK_DISABLED is set"
			);
		} else if ("msta_s_2s19m2".equals(specId)) {
			assertEquals(
				VehicleHologramRenderer.moduleFillColor(HealthTier.DESTROYED, false),
				firstGroupFill(dmgHolo.moduleQuads(), "spade_jack"),
				"Msta-S spade_jack must show DESTROYED when EXT_FLAG_JACK_DISABLED is set"
			);
		}

		// 3) 3D X-Ray PiP mesh builder + bone damage tier map (handles tracksLeft==null on 6x6!).
		RigPose pose = new RigPose(
			0.3f, 0.4f, 0.0f, 0.0f,
			new float[trackWheelCount], new float[trackWheelCount],
			0.0f, 0.0f, false
		);
		Map<String, Matrix4f> bones = VehicleRigSolver.solveHullLocalBones(va.geo(), va.spec(), pose, 1.0f, 0.25f, 0.0f);
		ModelBounds bounds = VehicleXRay3DMeshBuilder.computeModelBounds(va.geo(), va.spec(), bones);
		assertTrue(bounds.radiusM() >= 2.8f && bounds.radiusM() <= 8.5f, "3D bounds radius out of range on " + specId + ": " + bounds.radiusM());

		Map<String, ModuleVisualState> visualStates = Sector0HudRenderer.buildLiveModuleVisualStates(
			va.spec(), damaged, 0, extFlags, 0b1111
		);
		assertEquals(DamageVisualTier.DESTROYED, visualStates.get("fire_control_computer").tier());
		List<InternalBox> boxesFull = VehicleXRay3DMeshBuilder.buildInternalModules(va.spec(), bones, visualStates, bustleAmmo, hullAmmo, false);
		List<InternalBox> boxesLow = VehicleXRay3DMeshBuilder.buildInternalModules(va.spec(), bones, visualStates, 0, 1, false);
		assertFalse(boxesFull.isEmpty());
		assertTrue(boxesFull.stream().anyMatch(b -> b.kind() == ModuleKind.FIRE_CONTROL_COMPUTER), "missing 3D FCC on " + specId);

		Map<String, DamageVisualTier> boneTiers = VehicleXRayPipRenderer.buildModuleBoneDamageTiers(va.spec(), visualStates);
		assertFalse(
			boxesFull.stream().anyMatch(b -> b.kind() == ModuleKind.WHEEL_TIRE || b.kind() == ModuleKind.STABILIZER_JACK),
			"exterior wheels/outriggers must use translucent .geo.json bones instead of bulky opaque internal boxes on " + specId
		);
		if (wheeled) {
			long fullPodBoxes = boxesFull.stream().filter(b -> "rocket_pod_main".equals(b.moduleId())).count();
			long lowPodBoxes = boxesLow.stream().filter(b -> "rocket_pod_main".equals(b.moduleId())).count();
			assertTrue(fullPodBoxes > lowPodBoxes, "RocketPod 3D rounds must deplete on " + specId);
			assertEquals(DamageVisualTier.LIGHT, boneTiers.get("wheel_fl"));
			assertEquals(DamageVisualTier.DESTROYED, boneTiers.get("wheel_rr"));
			assertEquals(DamageVisualTier.DESTROYED, boneTiers.get("outrigger_left"));
			assertEquals(DamageVisualTier.DESTROYED, boneTiers.get("outrigger_right"));
		} else if ("msta_s_2s19m2".equals(specId)) {
			assertEquals(DamageVisualTier.DESTROYED, boneTiers.get("spade_rear"));
		}
	}

	@Test
	void calloutAnchorLatchStaysPinnedUntilLookingAtAirThenRelatches() {
		Sector0HudRenderer.CalloutAnchorLatch latch = new Sector0HudRenderer.CalloutAnchorLatch();

		// Frame 1: first gaze lands on (1.0, 65.5, -2.0) on vehicle 7 -> latches that exact spot.
		latch.beginFrame();
		double[] first = latch.resolve("veh:7:hull", new double[] {1.0, 65.5, -2.0}, -1, null);
		latch.endFrame();
		assertArrayEquals(new double[] {1.0, 65.5, -2.0}, first, 1e-6);

		// Frame 2: player moves camera/crosshair across vehicle 7 to (1.8, 66.1, -0.4) -> MUST stay pinned at first spot!
		latch.beginFrame();
		double[] pinned = latch.resolve("veh:7:hull", new double[] {1.8, 66.1, -0.4}, -1, null);
		latch.endFrame();
		assertArrayEquals(new double[] {1.0, 65.5, -2.0}, pinned, 1e-6);

		// Frame 3: player looks away onto air (no callout rendered) -> latch clears!
		latch.beginFrame();
		latch.endFrame();

		// Frame 4: player looks back at vehicle 7 at (1.8, 66.1, -0.4) -> latches the new spot!
		latch.beginFrame();
		double[] relatched = latch.resolve("veh:7:hull", new double[] {1.8, 66.1, -0.4}, -1, null);
		latch.endFrame();
		assertArrayEquals(new double[] {1.8, 66.1, -0.4}, relatched, 1e-6);
	}

	private static int firstGroupFill(List<ProjectedQuad> quads, String groupId) {
		for (ProjectedQuad q : quads) {
			if (groupId.equals(q.groupId())) {
				return q.fillArgb();
			}
		}
		throw new AssertionError("Missing quad for group `" + groupId + "`");
	}
}

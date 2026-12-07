package com.sector0.client.model;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.GeoModel.BakedQuad;
import com.sector0.client.model.GeoModel.BakedVertex;
import com.sector0.client.model.OrdnanceAssetRegistry.OrdnanceAssets;
import com.sector0.client.model.VehicleSpec.ShellDef;
import com.sector0.client.model.VehicleSpec.ShellKind;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import com.sector0.client.model.VehicleSpec.WeaponRole;
import com.sector0.client.render.Sector0ShaderBridge;
import com.sector0.client.render.Sector0WorldRenderer;
import com.sector0.client.vfx.ShellCasingPool;
import com.sector0.client.vfx.ShellCasingPool.ShellCasing;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.Optional;
import org.joml.Matrix4f;
import org.joml.Quaternionf;
import org.joml.Vector3f;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class OrdnanceAssetRegistryTest {

	@ParameterizedTest
	@CsvSource({
		"apfsds_120_125,   0.84, 0.42, 0.00, 0.0, 18.0",
		"heat_he_120_125,  0.75, 0.37, 0.00, 0.0, 32.0",
		"artillery_155_he, 0.91, 0.45, 0.00, 0.0, 45.0",
		"rocket_122_grad,  2.87, 1.43, 0.22, 3.4, 12.0",
		"rocket_227_gmlrs, 3.94, 1.98, 0.36, 5.2,  8.0",
		"casing_120_stub,  0.15, 0.00, 0.00, 0.0,  0.0",
		"casing_152_brass, 0.51, 0.00, 0.00, 0.0,  0.0",
		"casing_127_brass, 0.16, 0.00, 0.00, 0.0,  0.0"
	})
	void loadsAllEightOrdnanceAssetsWithCalibratedMetersOutwardNormalsAndNoseAlongNegZ(
		String id,
		float expectedLengthM,
		float expectedNozzleBackM,
		float expectedPlumeRadiusM,
		float expectedPlumeLenM,
		float expectedSpinRadPerSec
	) throws Exception {
		String base = "/assets/sector0/ordnance/" + id + "/";
		try (InputStream geoStream = getClass().getResourceAsStream(base + id + ".geo.json");
			 InputStream texStream = getClass().getResourceAsStream(base + id + ".png")) {
			assertNotNull(geoStream, "missing packaged geo.json for " + id);
			assertNotNull(texStream, "missing packaged png texture for " + id);
			assertTrue(geoStream.readAllBytes().length > 500, "geo.json unexpectedly small for " + id);
			assertTrue(texStream.readAllBytes().length > 200, "png unexpectedly small for " + id);
		}
		assertNull(
			getClass().getResourceAsStream(base + id + ".bbmodel"),
			"bbmodel source backup must be excluded from packaged resources for " + id
		);

		OrdnanceAssetRegistry registry = new OrdnanceAssetRegistry();
		Optional<OrdnanceAssets> loadedOpt = registry.get(id);
		assertTrue(loadedOpt.isPresent(), "failed to load ordnance asset: " + id);
		OrdnanceAssets ord = loadedOpt.get();

		assertEquals(id, ord.id());
		assertEquals("sector0:ordnance/" + id + "/" + id + ".png", ord.textureId().toString());
		assertFalse(ord.flatQuadsMeters().isEmpty(), "expected non-empty baked quads for " + id);
		assertEquals(expectedNozzleBackM, ord.meta().nozzleBackOffsetM(), 1e-4f);
		assertEquals(expectedPlumeRadiusM, ord.meta().plumeRadiusM(), 1e-4f);
		assertEquals(expectedPlumeLenM, ord.meta().plumeLenM(), 1e-4f);
		assertEquals(expectedSpinRadPerSec, ord.meta().spinRadPerSec(), 1e-4f);

		float minZ = Float.POSITIVE_INFINITY;
		float maxZ = Float.NEGATIVE_INFINITY;
		float maxRadialM = 0.0f;
		for (BakedQuad q : ord.flatQuadsMeters()) {
			Vector3f v0 = new Vector3f(q.v0().x(), q.v0().y(), q.v0().z());
			Vector3f v1 = new Vector3f(q.v1().x(), q.v1().y(), q.v1().z());
			Vector3f v2 = new Vector3f(q.v2().x(), q.v2().y(), q.v2().z());
			Vector3f cross = v1.sub(v0, new Vector3f()).cross(v2.sub(v0, new Vector3f()));
			assertTrue(cross.lengthSquared() > 1e-12f, "degenerate quad in " + id);
			cross.normalize();
			Vector3f normal = new Vector3f(q.nx(), q.ny(), q.nz());
			assertEquals(1.0f, normal.length(), 1e-3f, "non-unit normal in " + id);
			assertTrue(cross.dot(normal) > 0.99f, "outward CCW winding/normal mismatch in " + id + ": dot=" + cross.dot(normal));

			for (BakedVertex v : q.vertices()) {
				assertTrue(Float.isFinite(v.x()) && Float.isFinite(v.y()) && Float.isFinite(v.z()));
				assertTrue(v.u() >= -1e-4f && v.u() <= 1.0001f, "UV u out of [0,1] in " + id + ": " + v.u());
				assertTrue(v.v() >= -1e-4f && v.v() <= 1.0001f, "UV v out of [0,1] in " + id + ": " + v.v());
				minZ = Math.min(minZ, v.z());
				maxZ = Math.max(maxZ, v.z());
				maxRadialM = Math.max(maxRadialM, (float) Math.hypot(v.x(), v.y()));
			}
		}

		float lengthM = maxZ - minZ;
		assertEquals(
			expectedLengthM, lengthM, 0.05f,
			"calibrated 1:1 meter length mismatch for " + id + " (minZ=" + minZ + ", maxZ=" + maxZ + ")"
		);
		assertEquals(lengthM, ord.lengthM(), 1e-4f);
		assertTrue(minZ < 0.0f && maxZ > 0.0f, "model must span -Z nose to +Z tail around origin for " + id);

		// For all 5 projectiles: pointed nose at -Z (smaller radius near minZ than body/fins) and tail/nozzle at +Z.
		if (expectedNozzleBackM > 0.0f) {
			assertEquals(expectedNozzleBackM, maxZ, 0.05f, "nozzle/tail +Z offset mismatch for " + id);
			float noseZoneLimit = minZ + lengthM * 0.08f;
			float noseMaxRadialM = 0.0f;
			for (BakedQuad q : ord.flatQuadsMeters()) {
				for (BakedVertex v : q.vertices()) {
					if (v.z() <= noseZoneLimit) {
						noseMaxRadialM = Math.max(noseMaxRadialM, (float) Math.hypot(v.x(), v.y()));
					}
				}
			}
			assertTrue(
				noseMaxRadialM < maxRadialM * 0.85f,
				"expected tapered nose along -Z for " + id + " (noseR=" + noseMaxRadialM + ", maxR=" + maxRadialM + ")"
			);
		}
	}

	@Test
	void missingOrUnsafeOrdnanceIdsReturnEmptyGracefully() {
		OrdnanceAssetRegistry registry = new OrdnanceAssetRegistry();
		assertTrue(registry.get(null).isEmpty());
		assertTrue(registry.get("").isEmpty());
		assertTrue(registry.get("   ").isEmpty());
		assertTrue(registry.get("nonexistent_shell_xyz").isEmpty());
		assertTrue(registry.get("../vehicles/m1a2_sepv3_abrams").isEmpty());
	}

	@Test
	void resolversCoverAllFiveMbtsAndFourArtilleryMlrsVehiclesWithoutSpecEdits() {
		OrdnanceAssetRegistry ordReg = new OrdnanceAssetRegistry();
		VehicleAssetRegistry vehReg = new VehicleAssetRegistry();

		String[] allVehicles = {
			"m1a2_sepv3_abrams", "t90m_proryv", "leopard_2a7v", "t72b3", "t55am",
			"pzh_2000", "msta_s_2s19m2", "bm21_grad", "m142_himars"
		};
		for (String vehId : allVehicles) {
			VehicleSpec spec = vehReg.get(vehId).spec();
			for (ShellDef s : spec.shells()) {
				String modelId = OrdnanceAssetRegistry.resolveProjectileModelId(
					s.projectileModelId(), s.kind(), s.caliberMm()
				);
				float scale = OrdnanceAssetRegistry.resolveProjectileRenderScale(
					s.projectileModelId(), s.projectileRenderScale(), s.kind(), s.caliberMm()
				);
				if (s.kind() == ShellKind.BULLET) {
					assertNull(modelId, "bullet shell should stay ribbon-only on " + vehId + "/" + s.id());
				} else {
					assertNotNull(modelId, "expected 3D ordnance model for " + vehId + "/" + s.id());
					assertTrue(ordReg.get(modelId).isPresent(), "resolved model must load: " + modelId);
					assertTrue(scale >= 0.8f && scale <= 2.0f, "sane render scale for " + vehId + "/" + s.id() + ": " + scale);
				}
			}
			for (WeaponDef w : spec.weapons()) {
				if (w.casingEjectPos() == null) {
					continue;
				}
				float cal = spec.findShell(w.ammoIds().getFirst()).orElseThrow().caliberMm();
				String casingId = OrdnanceAssetRegistry.resolveCasingModelId(w.casingModelId(), w.role(), cal);
				float casingScale = OrdnanceAssetRegistry.resolveCasingRenderScale(w.casingRenderScale(), cal);
				assertNotNull(casingId, "expected 3D casing model for " + vehId + "/" + w.id());
				assertTrue(ordReg.get(casingId).isPresent(), "resolved casing must load: " + casingId);
				assertTrue(casingScale >= 0.7f && casingScale <= 2.0f, "sane casing scale for " + vehId + "/" + w.id());
			}
		}

		// Exact §5.3 mapping checks.
		assertEquals("apfsds_120_125", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.APFSDS, 120.0f));
		assertEquals(1.35f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.APFSDS, 120.0f), 1e-4f);
		assertEquals(1.15f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.APFSDS, 100.0f), 1e-4f);

		assertEquals("heat_he_120_125", OrdnanceAssetRegistry.resolveProjectileModelId("", ShellKind.HEAT, 125.0f));
		assertEquals("heat_he_120_125", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.HE, 100.0f));
		assertEquals("heat_he_120_125", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.APHE, 100.0f));
		assertEquals(1.30f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.HEAT, 120.0f), 1e-4f);
		assertEquals(1.10f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.HE, 100.0f), 1e-4f);

		assertEquals("artillery_155_he", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.HE, 155.0f));
		assertEquals("artillery_155_he", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.GUIDED_ARTILLERY, 152.0f));
		assertEquals("artillery_155_he", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.SMOKE_SHELL, 155.0f));
		assertEquals(1.25f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.HE, 155.0f), 1e-4f);
		assertEquals(1.22f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.HE, 152.0f), 1e-4f);

		assertEquals("rocket_122_grad", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.ROCKET, 122.0f));
		assertEquals("rocket_227_gmlrs", OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.GUIDED_ROCKET, 227.0f));
		assertEquals(1.0f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.ROCKET, 122.0f), 1e-4f);
		assertEquals(1.0f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.0f, ShellKind.GUIDED_ROCKET, 227.0f), 1e-4f);
		assertNull(OrdnanceAssetRegistry.resolveProjectileModelId(null, ShellKind.BULLET, 12.7f));

		// Explicit overrides take priority.
		assertEquals("custom_round", OrdnanceAssetRegistry.resolveProjectileModelId("custom_round", ShellKind.HE, 120.0f));
		assertEquals(1.75f, OrdnanceAssetRegistry.resolveProjectileRenderScale(1.75f, ShellKind.HE, 120.0f), 1e-4f);

		// Casing model & scale fallbacks.
		assertEquals("casing_120_stub", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.MAIN_CANNON, 120.0f));
		assertEquals("casing_120_stub", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.MAIN_CANNON, 125.0f));
		assertEquals("casing_152_brass", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.MAIN_CANNON, 100.0f));
		assertEquals("casing_152_brass", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.ARTILLERY_HOWITZER, 152.0f));
		assertEquals("casing_127_brass", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.RCWS_MG, 12.7f));
		assertEquals("casing_127_brass", OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.RCWS_MG, 7.62f));
		assertNull(OrdnanceAssetRegistry.resolveCasingModelId(null, WeaponRole.MLRS_LAUNCHER, 227.0f));

		assertEquals(1.40f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.0f, 120.0f), 1e-4f);
		assertEquals(1.15f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.0f, 152.0f), 1e-4f);
		assertEquals(0.85f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.0f, 100.0f), 1e-4f);
		assertEquals(1.70f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.0f, 12.7f), 1e-4f);
		assertEquals(1.05f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.0f, 7.62f), 1e-4f);
		assertEquals(1.33f, OrdnanceAssetRegistry.resolveCasingRenderScale(1.33f, 12.7f), 1e-4f);
	}

	@Test
	void shellCasingPoolResolvesModelIdAndScaleForBackwardCompatibleAndExplicitSpawns() {
		ShellCasingPool pool = new ShellCasingPool();
		pool.spawn(0.0, 65.0, 0.0, 1.0f, 1.0f, 0.0f, 120.0f);
		pool.spawn(1.0, 65.0, 0.0, 1.0f, 1.0f, 0.0f, 152.0f);
		pool.spawn(2.0, 65.0, 0.0, 1.0f, 1.0f, 0.0f, 12.7f);
		pool.spawn(3.0, 65.0, 0.0, 1.0f, 1.0f, 0.0f, 7.62f);
		pool.spawn(4.0, 65.0, 0.0, 1.0f, 1.0f, 0.0f, 152.0f, "casing_152_brass", 1.25f);

		var active = pool.active();
		assertEquals(5, active.size());

		ShellCasing c120 = active.get(0);
		assertEquals("casing_120_stub", c120.casingModelId());
		assertEquals(1.40f, c120.renderScale(), 1e-4f);

		ShellCasing c152 = active.get(1);
		assertEquals("casing_152_brass", c152.casingModelId());
		assertEquals(1.15f, c152.renderScale(), 1e-4f);
		assertEquals(ShellCasingPool.BRASS_152_LENGTH_M, c152.lengthM(), 1e-4f);

		ShellCasing c127 = active.get(2);
		assertEquals("casing_127_brass", c127.casingModelId());
		assertEquals(1.70f, c127.renderScale(), 1e-4f);

		ShellCasing c762 = active.get(3);
		assertEquals("casing_127_brass", c762.casingModelId());
		assertEquals(1.05f, c762.renderScale(), 1e-4f);

		ShellCasing cExplicit = active.get(4);
		assertEquals("casing_152_brass", cExplicit.casingModelId());
		assertEquals(1.25f, cExplicit.renderScale(), 1e-4f);
	}

	@Test
	void projectileOrientationAlignsNegZNoseAlongVelocityWithAxialSpinAndLongRenderRange() {
		assertTrue(Sector0WorldRenderer.MAX_PROJECTILE_RENDER_DIST_M >= 1400.0f);

		Vector3f[] dirs = {
			new Vector3f(0.0f, 0.0f, -1.0f),
			new Vector3f(0.0f, 0.0f, 1.0f),
			new Vector3f(1.0f, 0.0f, 0.0f),
			new Vector3f(0.2f, 0.85f, -0.49f).normalize(),
			new Vector3f(-0.12f, -0.98f, 0.15f).normalize()
		};
		for (Vector3f dir : dirs) {
			Quaternionf q0 = Sector0WorldRenderer.computeProjectileOrientation(dir.x, dir.y, dir.z, 0.0f);
			Quaternionf qSpin = Sector0WorldRenderer.computeProjectileOrientation(dir.x, dir.y, dir.z, 1.75f);

			Vector3f nose0 = q0.transform(new Vector3f(0.0f, 0.0f, -1.0f));
			Vector3f noseSpin = qSpin.transform(new Vector3f(0.0f, 0.0f, -1.0f));
			assertEquals(dir.x, nose0.x, 1e-4f);
			assertEquals(dir.y, nose0.y, 1e-4f);
			assertEquals(dir.z, nose0.z, 1e-4f);
			assertEquals(dir.x, noseSpin.x, 1e-4f);
			assertEquals(dir.y, noseSpin.y, 1e-4f);
			assertEquals(dir.z, noseSpin.z, 1e-4f);

			// Radial fin must rotate around the velocity axis without changing distance from axis.
			Vector3f fin0 = q0.transform(new Vector3f(1.0f, 0.0f, 0.0f));
			Vector3f finSpin = qSpin.transform(new Vector3f(1.0f, 0.0f, 0.0f));
			assertEquals(0.0f, finSpin.dot(dir), 1e-4f);
			assertEquals((float) Math.cos(1.75f), fin0.dot(finSpin), 1e-4f);
		}
	}

	@Test
	void shaderLightBridgeSupportsLongRangeArtilleryLightsAndPreserves896ByteUbo() throws Exception {
		assertEquals(896, Sector0ShaderBridge.UBO_SIZE_BYTES);
		assertEquals(56, Sector0ShaderBridge.UBO_VEC4_COUNT);

		Sector0ShaderBridge.beginFrame(new Matrix4f(), new Matrix4f(), 0.9f, 0.0f, 0.1f, 0.12f, 0.18f, false);
		// Large rocket plume / artillery blast light (rangeM >= 24) at 250 m from camera must NOT be culled!
		Sector0ShaderBridge.addPointLight(0.0, 80.0, -250.0, 0.0, 64.0, 0.0, 28.0f, 1.0f, 0.58f, 0.16f, 3.5f);
		Sector0ShaderBridge.addSpotLight(0.0, 66.0, -250.0, 0.0, 64.0, 0.0, 0.0f, 0.0f, 1.0f, 0.5f, 32.0f, 1.0f, 0.44f, 0.08f, 4.0f);
		// Small close-range light (rangeM < 24) at 250 m must still be culled cleanly.
		Sector0ShaderBridge.addPointLight(0.0, 66.0, -250.0, 0.0, 64.0, 0.0, 10.0f, 1.0f, 0.8f, 0.4f, 1.0f);
		assertEquals(2, Sector0ShaderBridge.pendingLightCount());

		try (InputStream fsh = getClass().getResourceAsStream("/assets/sector0/shaders/post/s0_dynamic_light.fsh")) {
			assertNotNull(fsh, "missing s0_dynamic_light.fsh");
			String src = new String(fsh.readAllBytes(), StandardCharsets.UTF_8);
			assertTrue(src.contains("surfDist < 420.0"), "expected upgraded 420m surface light guard in s0_dynamic_light.fsh");
			assertFalse(src.contains("surfDist < 160.0"), "legacy 160m guard should be replaced");
			assertTrue(src.contains("LPosR[16]") && src.contains("LDirC[16]") && src.contains("LColI[16]"));
		}
	}
}

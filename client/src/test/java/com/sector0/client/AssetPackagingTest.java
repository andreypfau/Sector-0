package com.sector0.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.GeoModel;
import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleAssetRegistry.VehicleAssets;
import com.sector0.client.model.VehicleSpec;
import com.sector0.client.model.VehicleSpec.ArmorPlateDef;
import com.sector0.client.model.VehicleSpec.ExhaustDef;
import com.sector0.client.model.VehicleSpec.HeadlightDef;
import com.sector0.client.model.VehicleSpec.ModuleDef;
import com.sector0.client.model.VehicleSpec.ModuleKind;
import com.sector0.client.model.VehicleSpec.NationId;
import com.sector0.client.model.VehicleSpec.OpticDef;
import com.sector0.client.model.VehicleSpec.ReticleStyle;
import com.sector0.client.model.VehicleSpec.SeatDef;
import com.sector0.client.model.VehicleSpec.SmokeLauncherDef;
import com.sector0.client.model.VehicleSpec.TrackSideDef;
import com.sector0.client.model.VehicleSpec.WeaponDef;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.CsvSource;

class AssetPackagingTest {
	@Test
	void packagesCanonicalAbramsAssetsWithoutDuplication() throws Exception {
		String base = "/assets/sector0/vehicles/m1a2_sepv3_abrams/";
		try (var geo = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.geo.json");
			 var spec = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.sector0.json");
			 var tex = getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.png")) {
			assertNotNull(geo, "geo.json must be packaged from ../assets/vehicles");
			assertNotNull(spec, "sector0.json must be packaged from ../assets/vehicles");
			assertNotNull(tex, "texture png must be packaged from ../assets/vehicles");
			assertTrue(geo.readAllBytes().length > 10_000);
			assertTrue(spec.readAllBytes().length > 10_000);
			assertTrue(tex.readAllBytes().length > 10_000);
		}
		assertNull(getClass().getResourceAsStream(base + "m1a2_sepv3_abrams.bbmodel"),
			"bbmodel source backup must not be shipped inside client JAR");

		VehicleSpec abrams = new VehicleAssetRegistry().get("m1a2_sepv3_abrams").spec();
		assertEquals(290.0f, abrams.mobility().suspensionStiffness(), 1e-4f);
		assertEquals(52.0f, abrams.mobility().suspensionDamping(), 1e-4f);
		assertEquals(-39.5f, abrams.findOptic("gunner_primary").orElseThrow().pos()[2], 1e-4f);
		assertEquals(50.0f, abrams.findOptic("commander_citv").orElseThrow().pos()[1], 1e-4f);
		assertEquals(-10.5f, abrams.findOptic("rcws_crows_sight").orElseThrow().pos()[2], 1e-4f);
		assertTrue(abrams.findModule("left_track").isPresent());
		assertTrue(abrams.findModule("right_track").isPresent());
		assertTrue(abrams.findModule("barrel_tube").isPresent());
		assertTrue(abrams.findModule("gunner_optics").isPresent());
		assertEquals(VehicleSpec.NationId.USA, abrams.nation());
		assertEquals(VehicleSpec.EngineKind.TURBINE, abrams.mobility().engineKind());
		assertTrue(abrams.mobility().hasEss());
		assertEquals(200, abrams.findWeapon("coax_m240").orElseThrow().magCapacity());
		assertEquals(3, abrams.findOptic("gunner_primary").orElseThrow().flirGen());
	}

	@ParameterizedTest
	@CsvSource({
		"m1a2_sepv3_abrams, USA, 7, 4, 4, NATO_ABRAMS, 3",
		"t90m_proryv,       RU,  6, 3, 4, RU_SOSNA,    3",
		"leopard_2a7v,      DE,  7, 4, 3, NATO_LEOPARD,3",
		"t72b3,             RU,  6, 3, 4, RU_SOSNA,    2",
		"t55am,             RU,  5, 4, 4, RU_TSHSM,    0"
	})
	void loadsAllFiveTankPacksWithValidSpecsOpticsModulesAndZeroMissingBones(
		String specId,
		NationId expectedNation,
		int expectedWheelsPerSide,
		int expectedCrewModules,
		int expectedSeats,
		ReticleStyle expectedReticle,
		int expectedGunnerFlirGen
	) throws Exception {
		String base = "/assets/sector0/vehicles/" + specId + "/";
		try (var geoStream = getClass().getResourceAsStream(base + specId + ".geo.json");
			 var specStream = getClass().getResourceAsStream(base + specId + ".sector0.json");
			 var texStream = getClass().getResourceAsStream(base + specId + ".png")) {
			assertNotNull(geoStream, "missing geo.json for " + specId);
			assertNotNull(specStream, "missing sector0.json for " + specId);
			assertNotNull(texStream, "missing png texture for " + specId);
			assertTrue(geoStream.readAllBytes().length > 1_000);
			assertTrue(specStream.readAllBytes().length > 1_000);
			assertTrue(texStream.readAllBytes().length > 1_000);
		}
		assertNull(getClass().getResourceAsStream(base + specId + ".bbmodel"),
			"bbmodel source must not be packaged for " + specId);

		VehicleAssets assets = new VehicleAssetRegistry().get(specId);
		VehicleSpec spec = assets.spec();
		GeoModel geo = assets.geo();

		assertEquals(specId, spec.id());
		assertEquals(expectedNation, spec.nation());
		assertEquals(expectedWheelsPerSide, spec.tracksLeft().roadwheelBones().size());
		assertEquals(expectedWheelsPerSide, spec.tracksRight().roadwheelBones().size());
		assertEquals(expectedWheelsPerSide, spec.tracksLeft().roadwheelCenters().size());
		assertEquals(expectedWheelsPerSide, spec.tracksRight().roadwheelCenters().size());

		long crewCount = spec.modules().stream().filter(m -> m.kind().isCrew()).count();
		assertEquals(expectedCrewModules, crewCount, "crew module count mismatch for " + specId);
		assertEquals(expectedSeats, spec.seats().size(), "seat count mismatch for " + specId);

		// Primary gunner optic checks (reticle style & FLIR generation).
		OpticDef gunnerOptic = spec.optics().stream()
			.filter(o -> o.id().startsWith("gunner"))
			.findFirst()
			.orElseThrow(() -> new AssertionError("missing gunner optic for " + specId));
		assertEquals(expectedReticle, gunnerOptic.reticleStyle());
		assertEquals(expectedGunnerFlirGen, gunnerOptic.flirGen());
		assertEquals(expectedGunnerFlirGen > 0, gunnerOptic.hasFlir());

		// Ready rack + CANNON_BARREL + OPTICS modules must exist on every tank.
		assertTrue(spec.modules().stream().anyMatch(m -> m.kind() == ModuleKind.AMMO_RACK && m.isReadyRack()),
			"expected at least one ready ammo rack on " + specId);
		assertTrue(spec.modules().stream().anyMatch(m -> m.kind() == ModuleKind.CANNON_BARREL),
			"expected CANNON_BARREL module on " + specId);
		assertTrue(spec.modules().stream().anyMatch(m -> m.kind() == ModuleKind.OPTICS),
			"expected OPTICS module on " + specId);

		// Zero missing bones across every spec bone reference.
		assertBoneExists(geo, specId, "turret.yawBone", spec.turret().yawBone());
		assertBoneExists(geo, specId, "turret.pitchBone", spec.turret().pitchBone());
		if (spec.turret().rcwsYawBone() != null) {
			assertBoneExists(geo, specId, "turret.rcwsYawBone", spec.turret().rcwsYawBone());
		}
		if (spec.turret().rcwsPitchBone() != null) {
			assertBoneExists(geo, specId, "turret.rcwsPitchBone", spec.turret().rcwsPitchBone());
		}
		for (TrackSideDef side : new TrackSideDef[] {spec.tracksLeft(), spec.tracksRight()}) {
			assertBoneExists(geo, specId, "track.rootBone", side.rootBone());
			assertBoneExists(geo, specId, "track.beltBoneToHide", side.beltBoneToHide());
			assertBoneExists(geo, specId, "track.idlerBone", side.idlerBone());
			assertBoneExists(geo, specId, "track.sprocketBone", side.sprocketBone());
			for (String wb : side.roadwheelBones()) {
				assertBoneExists(geo, specId, "track.roadwheel", wb);
			}
		}
		for (ArmorPlateDef p : spec.armorPlates()) {
			assertBoneExists(geo, specId, "armorPlate:" + p.id(), p.parentBone());
		}
		for (ModuleDef m : spec.modules()) {
			assertBoneExists(geo, specId, "module:" + m.id(), m.parentBone());
		}
		for (SeatDef s : spec.seats()) {
			assertBoneExists(geo, specId, "seat:" + s.id(), s.parentBone());
		}
		for (OpticDef o : spec.optics()) {
			assertBoneExists(geo, specId, "optic:" + o.id(), o.parentBone());
		}
		for (HeadlightDef h : spec.headlights()) {
			assertBoneExists(geo, specId, "headlight:" + h.id(), h.parentBone());
		}
		for (WeaponDef w : spec.weapons()) {
			assertBoneExists(geo, specId, "weapon:" + w.id(), w.parentBone());
			if (w.heatBone() != null) {
				assertBoneExists(geo, specId, "weapon.heatBone:" + w.id(), w.heatBone());
			}
			assertFalse(w.ammoIds().isEmpty(), "weapon has no ammo_ids: " + w.id());
			for (String ammoId : w.ammoIds()) {
				assertTrue(spec.findShell(ammoId).isPresent(), "missing shell " + ammoId + " in " + specId);
			}
		}
		for (SmokeLauncherDef sm : spec.smokeLaunchers()) {
			assertBoneExists(geo, specId, "smokeLauncher:" + sm.id(), sm.parentBone());
		}
		for (ExhaustDef ex : spec.exhausts()) {
			assertBoneExists(geo, specId, "exhaust:" + ex.id(), ex.parentBone());
		}
	}

	private static void assertBoneExists(GeoModel geo, String specId, String ref, String boneName) {
		assertTrue(geo.findBone(boneName).isPresent(),
			specId + " references missing geo bone `" + boneName + "` from " + ref);
	}
}

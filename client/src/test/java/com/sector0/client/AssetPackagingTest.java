package com.sector0.client;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.model.VehicleAssetRegistry;
import com.sector0.client.model.VehicleSpec;
import org.junit.jupiter.api.Test;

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
}

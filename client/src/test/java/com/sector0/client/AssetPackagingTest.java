package com.sector0.client;

import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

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
	}
}

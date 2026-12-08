package com.sector0.client.weapon;

import static org.junit.jupiter.api.Assertions.*;

import com.sector0.client.weapon.WeaponSpecLoader.AttachmentDef;
import com.sector0.client.weapon.WeaponSpecLoader.WeaponCatalog;
import org.junit.jupiter.api.Test;

final class WeaponOpticAndRigTest {
	@Test
	void javaCatalogMatchesRustOpticOcularMetadataAndNonFullscreenZoom() {
		WeaponCatalog cat = WeaponSpecLoader.loadDefaultCatalog();

		AttachmentDef kashtan = cat.attachment("optic_1p78_kashtan").orElseThrow();
		assertEquals(0.42f, cat.adsFovMult("optic_1p78_kashtan", false), 1e-4f);
		assertEquals(0.72f, kashtan.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.145f, kashtan.adsEyeReliefZM(), 1e-4f);

		AttachmentDef acog = cat.attachment("optic_acog_ta31").orElseThrow();
		assertEquals(0.30f, cat.adsFovMult("optic_acog_ta31", false), 1e-4f);
		assertEquals(0.88f, cat.adsFovMult("optic_acog_ta31", true), 1e-4f);
		assertEquals(0.68f, acog.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.140f, acog.adsEyeReliefZM(), 1e-4f);

		AttachmentDef valday = cat.attachment("optic_1p87").orElseThrow();
		assertEquals(0.85f, cat.adsFovMult("optic_1p87", false), 1e-4f);
		assertEquals(0.52f, valday.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.215f, valday.adsEyeReliefZM(), 1e-4f);

		AttachmentDef eotech = cat.attachment("optic_eotech_exps3").orElseThrow();
		assertEquals(0.85f, cat.adsFovMult("optic_eotech_exps3", false), 1e-4f);
		assertEquals(0.58f, eotech.ocularLensRadiusU(), 1e-4f);
		assertEquals(0.215f, eotech.adsEyeReliefZM(), 1e-4f);
	}
}

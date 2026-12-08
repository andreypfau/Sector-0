package com.sector0.client.medical.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayTab;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedWoundHit;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Optional;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

final class MedicalPipAndTrayTest {
	@Test
	void wound_hitbox_projection_enforces_minimum_16px_target_and_z_ordering() {
		WoundWireEntry frontWound = new WoundWireEntry(1, MedicalClientState.WOUND_LIGHT_BLEED, 0.5f, 0, 0.5f, 0.5f);
		WoundWireEntry backWound = new WoundWireEntry(2, MedicalClientState.WOUND_LODGED_SHRAPNEL, 0.6f, 1, 0.5f, 0.5f);
		DetailedZoneEntry thorax = new DetailedZoneEntry(
			BodyZone.THORAX, 70.0f, 85.0f, 85.0f, 0, List.of(backWound, frontWound)
		);

		BodyViewPose pose = new BodyViewPose(0.0f, 0.0f, null, 0.0f, false, 0, false);
		List<ProjectedWoundHit> hits = MedicalInspectionPipRenderer.projectWoundHitboxes(
			List.of(thorax), pose, 0, 0, 640, 360
		);
		assertEquals(2, hits.size());
		for (ProjectedWoundHit h : hits) {
			assertTrue(h.maxX() - h.minX() >= 16.0f, "hitbox width must be >= 16 px: " + (h.maxX() - h.minX()));
			assertTrue(h.maxY() - h.minY() >= 16.0f, "hitbox height must be >= 16 px: " + (h.maxY() - h.minY()));
		}

		// Both wounds project to the same screen center on front/back of thorax; Z-ordering must pick frontWound!
		ProjectedWoundHit frontHit = hits.stream().filter(h -> h.wound().woundId() == 1).findFirst().orElseThrow();
		Optional<ProjectedWoundHit> picked = MedicalInspectionPipRenderer.pickWoundAt(
			hits, frontHit.centerX(), frontHit.centerY()
		);
		assertTrue(picked.isPresent());
		assertEquals(1, picked.get().wound().woundId(), "front wound must beat back-face wound in Z-ordering");

		// Rotating body 180 degrees flips visibility so backWound is now in front.
		BodyViewPose backPose = new BodyViewPose(180.0f, 0.0f, null, 0.0f, false, 0, false);
		List<ProjectedWoundHit> backHits = MedicalInspectionPipRenderer.projectWoundHitboxes(
			List.of(thorax), backPose, 0, 0, 640, 360
		);
		ProjectedWoundHit backHit = backHits.stream().filter(h -> h.wound().woundId() == 2).findFirst().orElseThrow();
		Optional<ProjectedWoundHit> pickedBack = MedicalInspectionPipRenderer.pickWoundAt(
			backHits, backHit.centerX(), backHit.centerY()
		);
		assertTrue(pickedBack.isPresent());
		assertEquals(2, pickedBack.get().wound().woundId(), "after 180 deg rotation back wound must win Z-order");
	}

	@Test
	void drag_drop_tray_filters_tabs_and_highlights_compatible_items_for_zone() {
		List<InventoryEntry> inv = List.of(
			new InventoryEntry(0, MedicalAssetRegistry.ID_TOURNIQUET_CAT, 1, 1, 1),
			new InventoryEntry(1, MedicalAssetRegistry.ID_ASEPTIC_BANDAGE, 2, 2, 1),
			new InventoryEntry(2, MedicalAssetRegistry.ID_IFAK_MEDKIT, 300, 300, 1),
			new InventoryEntry(3, MedicalAssetRegistry.ID_ALU_SPLINT, 3, 3, 1),
			new InventoryEntry(4, MedicalAssetRegistry.ID_CMS_KIT, 5, 5, 1),
			new InventoryEntry(5, MedicalAssetRegistry.ID_ANALGIN_BLISTER, 4, 4, 1),
			new InventoryEntry(6, MedicalAssetRegistry.ID_ADRENALINE_SYRINGE, 100, 100, 1),
			new InventoryEntry(7, MedicalAssetRegistry.ID_WATER_BOTTLE, 4, 4, 1)
		);

		assertEquals(5, DragDropTrayWidget.filterForTab(inv, TrayTab.TRAUMA).size());
		assertEquals(2, DragDropTrayWidget.filterForTab(inv, TrayTab.PHARMA).size());
		// Medical screen strictly excludes food/provisions (only Травмы & Препараты tabs exist).
		assertEquals(2, TrayTab.values().length);
		assertEquals(null, DragDropTrayWidget.tabForItem(MedicalAssetRegistry.ID_WATER_BOTTLE));

		// HeavyBleed on LeftLeg highlights tourniquet_cat
		List<WoundWireEntry> legHeavy = List.of(new WoundWireEntry(1, MedicalClientState.WOUND_HEAVY_BLEED, 0.8f, 0, 0.5f, 0.5f));
		var legCards = DragDropTrayWidget.evaluateCompatibility(
			DragDropTrayWidget.filterForTab(inv, TrayTab.TRAUMA),
			BodyZone.LEFT_LEG, legHeavy, false, false, false
		);
		assertTrue(card(legCards, MedicalAssetRegistry.ID_TOURNIQUET_CAT).compatible());

		// HeavyBleed on Thorax highlights aseptic_bandage & ifak_medkit, NOT tourniquet_cat!
		List<WoundWireEntry> thoraxHeavy = List.of(new WoundWireEntry(2, MedicalClientState.WOUND_HEAVY_BLEED, 0.8f, 0, 0.5f, 0.5f));
		var thoraxCards = DragDropTrayWidget.evaluateCompatibility(
			DragDropTrayWidget.filterForTab(inv, TrayTab.TRAUMA),
			BodyZone.THORAX, thoraxHeavy, false, false, false
		);
		assertFalse(card(thoraxCards, MedicalAssetRegistry.ID_TOURNIQUET_CAT).compatible());
		assertTrue(card(thoraxCards, MedicalAssetRegistry.ID_ASEPTIC_BANDAGE).compatible());
		assertTrue(card(thoraxCards, MedicalAssetRegistry.ID_IFAK_MEDKIT).compatible());

		// Enclosed cab: alu_splint on leg and cms_kit are disabled with cramped-cab tooltip.
		List<WoundWireEntry> legFracture = List.of(new WoundWireEntry(3, MedicalClientState.WOUND_FRACTURE, 0.9f, 0, 0.5f, 0.5f));
		var cabCards = DragDropTrayWidget.evaluateCompatibility(
			DragDropTrayWidget.filterForTab(inv, TrayTab.TRAUMA),
			BodyZone.LEFT_LEG, legFracture, true, true, false
		);
		var splintCard = card(cabCards, MedicalAssetRegistry.ID_ALU_SPLINT);
		var cmsCard = card(cabCards, MedicalAssetRegistry.ID_CMS_KIT);
		assertTrue(splintCard.disabledByEnclosedCab());
		assertNotNull(splintCard.disabledReason());
		assertTrue(cmsCard.disabledByEnclosedCab());
		assertNotNull(cmsCard.disabledReason());
	}

	@Test
	void hint_profile_shows_first_pickup_once_and_minigame_hints_twice(@TempDir Path tempDir) throws Exception {
		Path file = tempDir.resolve("sector0_med_hints.json");
		MedicalHintProfile profile = MedicalHintProfile.load(file);

		assertTrue(profile.shouldShowFirstPickupHint(MedicalAssetRegistry.ID_ASEPTIC_BANDAGE));
		profile.markFirstPickupSeen(MedicalAssetRegistry.ID_ASEPTIC_BANDAGE);
		assertFalse(profile.shouldShowFirstPickupHint(MedicalAssetRegistry.ID_ASEPTIC_BANDAGE));

		assertTrue(profile.shouldShowProcedureHint("bandage_wrap"));
		profile.recordProcedureCompleted("bandage_wrap");
		assertTrue(profile.shouldShowProcedureHint("bandage_wrap"));
		profile.recordProcedureCompleted("bandage_wrap");
		assertFalse(profile.shouldShowProcedureHint("bandage_wrap"));

		profile.save();
		MedicalHintProfile reloaded = MedicalHintProfile.load(file);
		assertFalse(reloaded.shouldShowFirstPickupHint(MedicalAssetRegistry.ID_ASEPTIC_BANDAGE));
		assertFalse(reloaded.shouldShowProcedureHint("bandage_wrap"));
		assertTrue(reloaded.shouldShowProcedureHint("cms_surgery"));

		Files.writeString(file, "{corrupt json!!!");
		MedicalHintProfile recovered = MedicalHintProfile.load(file);
		assertTrue(recovered.shouldShowFirstPickupHint(MedicalAssetRegistry.ID_ASEPTIC_BANDAGE));
	}

	private static DragDropTrayWidget.TrayItemCard card(List<DragDropTrayWidget.TrayItemCard> cards, String itemId) {
		return cards.stream().filter(c -> c.entry().itemId().equals(itemId)).findFirst().orElseThrow();
	}
}

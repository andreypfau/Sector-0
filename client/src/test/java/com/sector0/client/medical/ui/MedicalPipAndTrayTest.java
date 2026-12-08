package com.sector0.client.medical.ui;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.sector0.client.medical.MedicalAssetRegistry;
import com.sector0.client.medical.MedicalClientState;
import com.sector0.client.medical.MedicalHintProfile;
import com.sector0.client.medical.ui.DragDropTrayWidget.InventoryEntry;
import com.sector0.client.medical.ui.DragDropTrayWidget.TrayTab;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.BodyViewPose;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ProjectedWoundHit;
import com.sector0.client.medical.ui.MedicalInspectionPipRenderer.ResolvedSkin;
import com.sector0.client.protocol.Sector0Messages.BodyZone;
import com.sector0.client.protocol.Sector0Messages.DetailedZoneEntry;
import com.sector0.client.protocol.Sector0Messages.LifeStateKind;
import com.sector0.client.protocol.Sector0Messages.MedicalInspectSnapshot;
import com.sector0.client.protocol.Sector0Messages.WoundWireEntry;
import com.sector0.client.state.ClientWorldState;
import java.awt.image.BufferedImage;
import java.io.InputStream;
import java.nio.file.Path;
import java.nio.file.Files;
import java.util.List;
import java.util.Optional;
import javax.imageio.ImageIO;
import net.minecraft.client.resources.DefaultPlayerSkin;
import net.minecraft.world.entity.player.PlayerModelType;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

final class MedicalPipAndTrayTest {
	@Test
	void wound_hitbox_projection_enforces_minimum_16px_target_and_backface_culling() {
		WoundWireEntry frontWound = new WoundWireEntry(1, MedicalClientState.WOUND_LIGHT_BLEED, 0.5f, 0, 0.5f, 0.5f);
		WoundWireEntry backWound = new WoundWireEntry(2, MedicalClientState.WOUND_LODGED_SHRAPNEL, 0.6f, 1, 0.8f, 0.5f);
		DetailedZoneEntry thorax = new DetailedZoneEntry(
			BodyZone.THORAX, 70.0f, 85.0f, 85.0f, 0, List.of(backWound, frontWound)
		);

		// At yaw=0 (front view), back-facing wound must be culled so back wounds cannot be clicked through the chest.
		BodyViewPose pose = new BodyViewPose(0.0f, 0.0f, null, 0.0f, false, 0, false);
		List<ProjectedWoundHit> hits = MedicalInspectionPipRenderer.projectWoundHitboxes(
			List.of(thorax), pose, 0, 0, 640, 360
		);
		assertEquals(1, hits.size(), "back-face wound must be culled from front view");
		ProjectedWoundHit frontHit = hits.getFirst();
		assertEquals(1, frontHit.wound().woundId());
		assertTrue(frontHit.maxX() - frontHit.minX() >= 16.0f, "hitbox width must be >= 16 px");
		assertTrue(frontHit.maxY() - frontHit.minY() >= 16.0f, "hitbox height must be >= 16 px");
		Optional<ProjectedWoundHit> picked = MedicalInspectionPipRenderer.pickWoundAt(
			hits, frontHit.centerX(), frontHit.centerY()
		);
		assertTrue(picked.isPresent());
		assertEquals(1, picked.get().wound().woundId());

		// Rotating body 180 degrees culls frontWound and exposes backWound on character's right (viewer's right > 320).
		BodyViewPose backPose = new BodyViewPose(180.0f, 0.0f, null, 0.0f, false, 0, false);
		List<ProjectedWoundHit> backHits = MedicalInspectionPipRenderer.projectWoundHitboxes(
			List.of(thorax), backPose, 0, 0, 640, 360
		);
		assertEquals(1, backHits.size(), "front-face wound must be culled from back view");
		ProjectedWoundHit backHit = backHits.getFirst();
		assertEquals(2, backHit.wound().woundId());
		assertTrue(backHit.centerX() > 320.0f, "back wound at surfaceU=0.8 (+X right) must project right of center at yaw=180");
		Optional<ProjectedWoundHit> pickedBack = MedicalInspectionPipRenderer.pickWoundAt(
			backHits, backHit.centerX(), backHit.centerY()
		);
		assertTrue(pickedBack.isPresent());
		assertEquals(2, pickedBack.get().wound().woundId());
	}

	@Test
	void resolved_skin_matches_model_type_atomically_and_npc_soldier_skin_is_fully_opaque() throws Exception {
		ResolvedSkin def = MedicalInspectionPipRenderer.defaultPlayerSkin();
		boolean expectedDefaultSlim = DefaultPlayerSkin.getDefaultSkin().model() == PlayerModelType.SLIM;
		assertEquals(expectedDefaultSlim, def.slim(), "default skin slim flag must match DefaultPlayerSkin model");
		if (def.texture().getPath().contains("/slim/")) {
			assertTrue(def.slim(), "slim skin texture must never be paired with slimArms=false");
		}

		ResolvedSkin npc = MedicalInspectionPipRenderer.resolveSkinForTarget(MedicalClientState.TARGET_RAGDOLL_NPC, null);
		assertEquals(MedicalInspectionPipRenderer.RAGDOLL_NPC_SKIN_TEXTURE, npc.texture());
		assertFalse(npc.slim(), "ragdoll NPC tactical soldier skin must use wide arms");

		try (InputStream in = getClass().getResourceAsStream("/assets/sector0/textures/entity/ragdoll_soldier_skin.png")) {
			assertNotNull(in, "ragdoll_soldier_skin.png resource must exist");
			BufferedImage img = ImageIO.read(in);
			assertNotNull(img);
			assertEquals(64, img.getWidth());
			assertEquals(64, img.getHeight());
			int[][] baseBoxes = {
				{0, 0, 8, 8, 8},    // HEAD
				{16, 16, 8, 12, 4}, // TORSO (THORAX + STOMACH)
				{40, 16, 4, 12, 4}, // RIGHT_ARM (wide)
				{32, 48, 4, 12, 4}, // LEFT_ARM (wide)
				{0, 16, 4, 12, 4},  // RIGHT_LEG
				{16, 48, 4, 12, 4}  // LEFT_LEG
			};
			for (int[] box : baseBoxes) {
				int u = box[0], v = box[1], w = box[2], h = box[3], d = box[4];
				assertOpaqueRect(img, u + d, v, w, d);
				assertOpaqueRect(img, u + d + w, v, w, d);
				assertOpaqueRect(img, u, v + d, d + w + d + w, h);
			}
		}
	}

	@Test
	void extrapolated_bleedout_ticks_down_smoothly_at_server_drain_rates_and_isolates_targets() {
		long t0 = 1_000_000_000L;
		long t1 = t0 + 1_000_000_000L; // +1.0 s
		long t5 = t0 + 5_000_000_000L; // +5.0 s (must clamp at 3.0 s)

		assertEquals(28.0f, ClientWorldState.extrapolatedBleedoutS(30.0f, t0, t1, true, false), 1e-4f);
		assertEquals(29.0f, ClientWorldState.extrapolatedBleedoutS(30.0f, t0, t1, false, true), 1e-4f);
		assertEquals(29.65f, ClientWorldState.extrapolatedBleedoutS(30.0f, t0, t1, false, false), 1e-4f);
		assertEquals(24.0f, ClientWorldState.extrapolatedBleedoutS(30.0f, t0, t5, true, false), 1e-4f);
		assertEquals(0.0f, ClientWorldState.extrapolatedBleedoutS(1.0f, t0, t1, true, false), 1e-4f);

		ClientWorldState ws = new ClientWorldState();
		List<DetailedZoneEntry> zones = List.of(
			new DetailedZoneEntry(BodyZone.HEAD, 35.0f, 35.0f, 35.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.THORAX, 0.0f, 85.0f, 85.0f, 0, List.of(
				new WoundWireEntry(1, MedicalClientState.WOUND_HEAVY_BLEED, 0.8f, 0, 0.5f, 0.5f)
			)),
			new DetailedZoneEntry(BodyZone.STOMACH, 70.0f, 70.0f, 70.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_ARM, 60.0f, 60.0f, 60.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_ARM, 60.0f, 60.0f, 60.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.RIGHT_LEG, 65.0f, 65.0f, 65.0f, 0, List.of())
		);
		ws.apply(new MedicalInspectSnapshot(
			MedicalClientState.TARGET_RAGDOLL_NPC, 42, LifeStateKind.DOWNED, 20.0f, 0.5f, 0.0f, zones
		), 1000L, t0);
		assertEquals(18.0f, ws.extrapolatedInspectBleedoutS(MedicalClientState.TARGET_RAGDOLL_NPC, 42, t1), 1e-4f);
		assertEquals(0.0f, ws.extrapolatedInspectBleedoutS(MedicalClientState.TARGET_RAGDOLL_NPC, 99, t1), 1e-4f);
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

		// CMS works on blacked-out Stomach (non-vital), NOT on blacked-out Thorax/Head (vital).
		var trauma = DragDropTrayWidget.filterForTab(inv, TrayTab.TRAUMA);
		var stomachBlacked = DragDropTrayWidget.evaluateCompatibility(
			trauma, BodyZone.STOMACH, List.of(), true, true, false, false, false
		);
		assertTrue(card(stomachBlacked, MedicalAssetRegistry.ID_CMS_KIT).compatible());
		var thoraxBlacked = DragDropTrayWidget.evaluateCompatibility(
			trauma, BodyZone.THORAX, List.of(), true, true, false, false, true, false, false
		);
		assertFalse(card(thoraxBlacked, MedicalAssetRegistry.ID_CMS_KIT).compatible());
		assertTrue(card(thoraxBlacked, MedicalAssetRegistry.ID_IFAK_MEDKIT).compatible());

		// Downed Thorax with torso HeavyBleed highlights IFAK (downed torso tamponade);
		// Downed Head while another zone bleeds does NOT highlight IFAK.
		var downedThoraxBleed = DragDropTrayWidget.evaluateCompatibility(
			trauma, BodyZone.THORAX, thoraxHeavy, true, true, false, false, true, true, true
		);
		assertTrue(card(downedThoraxBleed, MedicalAssetRegistry.ID_IFAK_MEDKIT).compatible());
		var downedHeadOtherBleed = DragDropTrayWidget.evaluateCompatibility(
			trauma, BodyZone.HEAD, List.of(), true, true, false, false, true, true, false
		);
		assertFalse(card(downedHeadOtherBleed, MedicalAssetRegistry.ID_IFAK_MEDKIT).compatible());

		// Client-side drop rejection explanations for CMS on vitals and IFAK on bleeding downed target.
		List<DetailedZoneEntry> bleedingDowned = List.of(
			new DetailedZoneEntry(BodyZone.HEAD, 35.0f, 35.0f, 35.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.THORAX, 0.0f, 85.0f, 85.0f, 0, List.of()),
			new DetailedZoneEntry(BodyZone.LEFT_LEG, 40.0f, 65.0f, 65.0f, 0, legHeavy)
		);
		assertNotNull(MedicalInspectionScreen.validateDropCompatibilityRu(
			MedicalAssetRegistry.ID_CMS_KIT, BodyZone.THORAX, bleedingDowned, LifeStateKind.DOWNED
		));
		assertNotNull(MedicalInspectionScreen.validateDropCompatibilityRu(
			MedicalAssetRegistry.ID_IFAK_MEDKIT, BodyZone.THORAX, bleedingDowned, LifeStateKind.DOWNED
		));
		List<DetailedZoneEntry> readyDowned = List.of(
			new DetailedZoneEntry(BodyZone.THORAX, 0.0f, 85.0f, 85.0f, 0, List.of())
		);
		assertNull(MedicalInspectionScreen.validateDropCompatibilityRu(
			MedicalAssetRegistry.ID_IFAK_MEDKIT, BodyZone.THORAX, readyDowned, LifeStateKind.DOWNED
		));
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

	private static void assertOpaqueRect(BufferedImage img, int x0, int y0, int w, int h) {
		for (int y = y0; y < y0 + h; y++) {
			for (int x = x0; x < x0 + w; x++) {
				int alpha = (img.getRGB(x, y) >>> 24) & 0xFF;
				assertEquals(255, alpha, "pixel (" + x + "," + y + ") must be fully opaque");
			}
		}
	}
}

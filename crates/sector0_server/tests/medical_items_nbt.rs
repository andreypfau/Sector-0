use bevy_app::{App, Update};
use bevy_ecs::prelude::{Commands, Query, Res};
use bevy_ecs::system::RunSystemOnce;
use mcrs_minecraft_engine_item::{ItemAppExt, ItemPlugin, Slots};
use mcrs_minecraft_engine_registries::test_item_table;
use mcrs_minecraft_game_mode::{GameMode, PlayerGameMode};
use mcrs_minecraft_item_component::{Builtin, Count, CustomData, PatchEntry};
use mcrs_minecraft_item_table::ItemTable;
use sector0_server::equipment_items::EquipmentRequestSource;
use sector0_server::medical_items::{
    ALL_MEDICAL_AND_PROVISION_IDS, ITEM_ID_ADRENALINE_SYRINGE, ITEM_ID_ANALGIN_BLISTER,
    ITEM_ID_CANTEEN_WATER, ITEM_ID_CMS_KIT, ITEM_ID_IFAK_MEDKIT, SECTOR0_BLISTER_MASK_KEY,
    SECTOR0_MED_CHARGES_KEY, SECTOR0_MED_MAX_CHARGES_KEY, build_medical_or_provision_stack_offline,
    canonical_medical_or_provision_id, compute_charge_consumption, consume_slot_charges,
    default_initial_charges, give_full_medkit, medical_item_max_stack,
    read_blister_mask_from_custom_data, read_medical_charges_from_custom_data,
    read_slot_medical_item,
};

#[test]
fn all_16_items_have_canonical_ids_proxy_kinds_and_initial_charges() {
    assert_eq!(ALL_MEDICAL_AND_PROVISION_IDS.len(), 16);
    for &id in ALL_MEDICAL_AND_PROVISION_IDS {
        assert_eq!(canonical_medical_or_provision_id(id), Some(id));
        let init = default_initial_charges(id);
        assert!(init > 0, "expected positive initial charges for {id}");
        let max_stack = medical_item_max_stack(id);
        assert!(
            (1..=6).contains(&max_stack),
            "unexpected max stack {max_stack} for {id}"
        );

        let stack = build_medical_or_provision_stack_offline(id, init)
            .expect("stack builds cleanly for every canonical ID");
        let data = stack
            .patch()
            .iter()
            .find_map(|entry| match entry {
                PatchEntry::Value(Builtin::CustomData(cd)) => Some(cd),
                _ => None,
            })
            .expect("CustomData present on stack");
        let has_model = stack
            .patch()
            .iter()
            .any(|e| matches!(e, PatchEntry::Value(Builtin::ItemModel(_))));
        let has_name = stack
            .patch()
            .iter()
            .any(|e| matches!(e, PatchEntry::Value(Builtin::ItemName(_))));
        let has_max_stack = stack.patch().iter().any(|e| {
            matches!(
                e,
                PatchEntry::Value(Builtin::MaxStackSize(ms)) if ms.0 == i32::from(max_stack)
            )
        });
        assert!(has_model, "ItemModel missing for {id}");
        assert!(has_name, "ItemName missing for {id}");
        assert!(has_max_stack, "MaxStackSize mismatch for {id}");
        let parsed = read_medical_charges_from_custom_data(data).expect("charges readable");
        assert_eq!(parsed.0, id);
        assert_eq!(parsed.1, init);
        assert_eq!(parsed.2, init);
    }

    assert_eq!(default_initial_charges(ITEM_ID_IFAK_MEDKIT), 300);
    assert_eq!(default_initial_charges(ITEM_ID_CMS_KIT), 5);
    assert_eq!(default_initial_charges(ITEM_ID_ANALGIN_BLISTER), 6);
    assert_eq!(default_initial_charges(ITEM_ID_ADRENALINE_SYRINGE), 100);
    assert_eq!(default_initial_charges(ITEM_ID_CANTEEN_WATER), 4);
    assert_eq!(SECTOR0_MED_CHARGES_KEY, "sector0_med_charges");
    assert_eq!(SECTOR0_MED_MAX_CHARGES_KEY, "sector0_med_max_charges");
    assert_eq!(SECTOR0_BLISTER_MASK_KEY, "sector0_blister_mask");
}

#[test]
fn survival_charge_decrement_replaces_stack_and_clears_on_zero() {
    // Consuming 2 pills from 6 leaves 4 remaining (keep stack).
    let after_pills =
        compute_charge_consumption(ITEM_ID_ANALGIN_BLISTER, 6, 2).expect("2 of 6 pills valid");
    assert_eq!(after_pills, Some(4));

    // Consuming final 25 (0.25 ml) from adrenaline_syringe clears stack to None.
    let after_syringe = compute_charge_consumption(ITEM_ID_ADRENALINE_SYRINGE, 25, 25)
        .expect("final 0.25 ml valid");
    assert_eq!(after_syringe, None);

    // Consuming final sip from canteen_water leaves 0 charges (kept refillable, NOT destroyed).
    let after_canteen =
        compute_charge_consumption(ITEM_ID_CANTEEN_WATER, 1, 1).expect("final canteen sip valid");
    assert_eq!(after_canteen, Some(0));

    // Consuming final 15 HP from IFAK clears stack to None.
    let after_ifak =
        compute_charge_consumption(ITEM_ID_IFAK_MEDKIT, 15, 15).expect("final 15 HP valid");
    assert_eq!(after_ifak, None);
}

#[test]
fn over_consumption_rejected_without_mutation() {
    // Requesting 3 pills when only 2 remain is rejected!
    assert_eq!(
        compute_charge_consumption(ITEM_ID_ANALGIN_BLISTER, 2, 3),
        None
    );
    // Requesting 0 charges or empty canteen sip is rejected!
    assert_eq!(
        compute_charge_consumption(ITEM_ID_ANALGIN_BLISTER, 6, 0),
        None
    );
    assert_eq!(
        compute_charge_consumption(ITEM_ID_CANTEEN_WATER, 0, 1),
        None
    );
}

#[test]
fn survival_item_plugin_charge_mutation_replaces_clears_and_preserves_canteen() {
    let mut app = App::new();
    app.add_plugins(ItemPlugin::default().in_schedule(Update));
    let source = app
        .allocate_request_source()
        .expect("allocate request source");
    app.insert_resource(EquipmentRequestSource(source));
    app.insert_resource(test_item_table());
    app.finish();
    app.cleanup();

    let player = app
        .world_mut()
        .spawn((Slots::new(36), PlayerGameMode(GameMode::Survival)))
        .id();

    // Grant all 16 items in a single tick into 16 distinct Survival inventory slots.
    let granted = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  players: Query<(&Slots, Option<&PlayerGameMode>)>,
                  table: Option<Res<ItemTable>>,
                  eq_src: Option<Res<EquipmentRequestSource>>| {
                let (slots, gm) = players.get(player).expect("player present");
                give_full_medkit(
                    player,
                    slots,
                    gm,
                    table.as_deref(),
                    false,
                    eq_src.map(|s| s.0),
                    &mut commands,
                )
            },
        )
        .expect("give_full_medkit runs");
    assert_eq!(granted, 16);
    app.update();

    // Locate analgin_blister, adrenaline_syringe, and canteen_water slots.
    let (analgin_slot, syringe_slot, canteen_slot) = app
        .world_mut()
        .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
            let slots = players.get(player).expect("slots");
            let mut a = None;
            let mut s = None;
            let mut c = None;
            for idx in 0..36u16 {
                if let Some((id, charges, max_c)) = read_slot_medical_item(slots, idx, &cd) {
                    assert_eq!(charges, max_c);
                    match id {
                        ITEM_ID_ANALGIN_BLISTER => a = Some(idx),
                        ITEM_ID_ADRENALINE_SYRINGE => s = Some(idx),
                        ITEM_ID_CANTEEN_WATER => c = Some(idx),
                        _ => {}
                    }
                }
            }
            (a.unwrap(), s.unwrap(), c.unwrap())
        })
        .expect("locate slots");

    // Consume 2 pills from 6-pill analgin blister -> 4 pills left with updated bitmask.
    let ok_pills = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  players: Query<(&Slots, Option<&PlayerGameMode>)>,
                  cd: Query<&CustomData>,
                  counts: Query<&Count>,
                  table: Option<Res<ItemTable>>,
                  eq_src: Option<Res<EquipmentRequestSource>>| {
                let (slots, gm) = players.get(player).unwrap();
                consume_slot_charges(
                    player,
                    analgin_slot,
                    2,
                    Some(0b0000_0101),
                    slots,
                    gm,
                    &cd,
                    &counts,
                    table.as_deref(),
                    false,
                    eq_src.map(|s| s.0),
                    &mut commands,
                )
            },
        )
        .unwrap();
    assert!(ok_pills);
    app.update();

    app.world_mut()
        .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
            let slots = players.get(player).unwrap();
            assert_eq!(
                read_slot_medical_item(slots, analgin_slot, &cd),
                Some((ITEM_ID_ANALGIN_BLISTER, 4, 6))
            );
            let stack = slots.get(usize::from(analgin_slot)).unwrap();
            let mask = read_blister_mask_from_custom_data(cd.get(stack).unwrap()).unwrap();
            assert_eq!(mask, 0b0011_1010);
        })
        .unwrap();

    // Over-consumption (request 5 pills when only 4 remain) returns false without mutating.
    let over = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  players: Query<(&Slots, Option<&PlayerGameMode>)>,
                  cd: Query<&CustomData>,
                  counts: Query<&Count>,
                  table: Option<Res<ItemTable>>,
                  eq_src: Option<Res<EquipmentRequestSource>>| {
                let (slots, gm) = players.get(player).unwrap();
                consume_slot_charges(
                    player,
                    analgin_slot,
                    5,
                    None,
                    slots,
                    gm,
                    &cd,
                    &counts,
                    table.as_deref(),
                    false,
                    eq_src.map(|s| s.0),
                    &mut commands,
                )
            },
        )
        .unwrap();
    assert!(!over);
    app.update();

    // Consume 75 then 25 from adrenaline_syringe -> slot cleared to None on 0.
    for dose in [75u16, 25u16] {
        let ok = app
            .world_mut()
            .run_system_once(
                move |mut commands: Commands,
                      players: Query<(&Slots, Option<&PlayerGameMode>)>,
                      cd: Query<&CustomData>,
                      counts: Query<&Count>,
                      table: Option<Res<ItemTable>>,
                      eq_src: Option<Res<EquipmentRequestSource>>| {
                    let (slots, gm) = players.get(player).unwrap();
                    consume_slot_charges(
                        player,
                        syringe_slot,
                        dose,
                        None,
                        slots,
                        gm,
                        &cd,
                        &counts,
                        table.as_deref(),
                        false,
                        eq_src.map(|s| s.0),
                        &mut commands,
                    )
                },
            )
            .unwrap();
        assert!(ok);
        app.update();
    }
    app.world_mut()
        .run_system_once(move |players: Query<&Slots>| {
            let slots = players.get(player).unwrap();
            assert!(
                slots.get(usize::from(syringe_slot)).is_none(),
                "depleted syringe must be cleared from Survival inventory"
            );
        })
        .unwrap();

    // Drain all 4 sips of canteen_water -> stays in slot at 0/4 charges (refillable!).
    let ok_canteen = app
        .world_mut()
        .run_system_once(
            move |mut commands: Commands,
                  players: Query<(&Slots, Option<&PlayerGameMode>)>,
                  cd: Query<&CustomData>,
                  counts: Query<&Count>,
                  table: Option<Res<ItemTable>>,
                  eq_src: Option<Res<EquipmentRequestSource>>| {
                let (slots, gm) = players.get(player).unwrap();
                consume_slot_charges(
                    player,
                    canteen_slot,
                    4,
                    None,
                    slots,
                    gm,
                    &cd,
                    &counts,
                    table.as_deref(),
                    false,
                    eq_src.map(|s| s.0),
                    &mut commands,
                )
            },
        )
        .unwrap();
    assert!(ok_canteen);
    app.update();
    app.world_mut()
        .run_system_once(move |players: Query<&Slots>, cd: Query<&CustomData>| {
            let slots = players.get(player).unwrap();
            assert_eq!(
                read_slot_medical_item(slots, canteen_slot, &cd),
                Some((ITEM_ID_CANTEEN_WATER, 0, 4))
            );
        })
        .unwrap();
}

#[test]
fn server_hold_ticks_follow_the_authored_medical_clips() {
    use sector0_medical::treatment::HeldMedicalItem;
    use sector0_medical::{
        BodyZone, CabContext, PlayerMedicalState, TargetRef, TreatmentLedger, WoundInstance,
        WoundKind,
    };
    use sector0_server::medical_items::med_item_kind_from_id;
    for (id, wound, clips) in [
        (
            "field_plaster",
            Some(WoundKind::LightBleed),
            vec![("peel_open", 1), ("press_apply", 1)],
        ),
        (
            "aseptic_bandage",
            Some(WoundKind::LightBleed),
            vec![("tear_pouch", 1), ("unwrap_step", 4)],
        ),
        (
            "tourniquet_cat",
            Some(WoundKind::HeavyBleed),
            vec![("deploy_loop", 1), ("twist_turn", 3), ("lock_clip", 1)],
        ),
        (
            "alu_splint",
            Some(WoundKind::Fracture),
            vec![("unfold", 1), ("fasten_strap_1", 1), ("fasten_strap_2", 1)],
        ),
        (
            "ifak_medkit",
            None,
            vec![("open_pouch", 1), ("dab_loop", 1)],
        ),
        (
            "cms_kit",
            Some(WoundKind::LodgedShrapnel),
            vec![("open_case", 1), ("forceps_grip", 1)],
        ),
        (
            "analgin_blister",
            None,
            vec![("pop_cells", 1), ("swallow_hand", 1)],
        ),
        (
            "charcoal_blister",
            None,
            vec![("pop_cells", 1), ("swallow_hand", 1)],
        ),
        (
            "adrenaline_syringe",
            None,
            vec![("dial_dose", 1), ("uncap_inject", 1)],
        ),
        (
            "morphine_syringe",
            None,
            vec![("dial_dose", 1), ("uncap_inject", 1)],
        ),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../assets/medical/{id}/{id}.animation.json"));
        let asset: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let ticks = clips
            .iter()
            .map(|(clip, n)| {
                let time =
                    asset["animations"][format!("animation.{id}.{clip}")]["animation_length"]
                        .as_f64()
                        .unwrap();
                (time * 20.).round() as u16 * n
            })
            .sum::<u16>();
        let zone = BodyZone::RightArm;
        let mut state = PlayerMedicalState::new();
        state.zone_mut(zone).hp -= 10.;
        if let Some(kind) = wound {
            state.zone_mut(zone).add_wound(WoundInstance {
                wound_id: 1,
                kind,
                severity_01: 0.25,
                surface_side: 0,
                surface_u: 0.5,
                surface_v: 0.5,
            });
        }
        let held = HeldMedicalItem {
            kind: med_item_kind_from_id(id).unwrap(),
            stack: 17,
            slot: 0,
            charges: default_initial_charges(id),
            count: 1,
            cells: None,
        };
        let session = TreatmentLedger::new()
            .start_hold(
                1,
                &state,
                TargetRef::SelfPlayer(1),
                &state,
                Some(zone),
                held,
                CabContext::OnFoot,
                0,
            )
            .unwrap();
        let expected_ticks = if matches!(id, "adrenaline_syringe" | "morphine_syringe") {
            46
        } else {
            ticks
        };
        assert_eq!(session.duration_ticks(), expected_ticks, "{id}");
    }
}

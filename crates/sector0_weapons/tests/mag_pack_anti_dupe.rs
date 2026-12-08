use sector0_weapons::{
    ActiveMagPackSession, AmmoBoxStack, AttachSlotKind, FireReject, MIN_PACK_STEP_MS,
    MagazineStack, PackReject, SwapReject, WeaponCatalog, WeaponInstanceState,
};

const CATALOG_JSON: &str = include_str!("../../../assets/weapons/weapons_catalog.json");

fn load_catalog() -> WeaponCatalog {
    WeaponCatalog::load_from_json(CATALOG_JSON).expect("catalog JSON must load cleanly")
}

#[test]
fn mixed_lifo_load_fires_last_loaded_first() {
    let mut mag = MagazineStack::new("mag_ak12_30", 30);
    assert!(mag.push_round(3)); // 545_t
    assert!(mag.push_round(3)); // 545_t
    assert!(mag.push_round(2)); // 545_bs (top)

    assert_eq!(mag.pop_round(), Some(2));
    assert_eq!(mag.pop_round(), Some(3));
    assert_eq!(mag.pop_round(), Some(3));
    assert_eq!(mag.pop_round(), None);
}

#[test]
fn ak12_vs_m4_bolt_lock_and_plus_one_chamber() {
    let catalog = load_catalog();

    // Start M4A1 with 1 round in chamber + 1 round in mag, fire both -> bolt locks open.
    let mut m4 =
        WeaponInstanceState::from_catalog_default(&catalog, "m4a1_block2", None).expect("m4");
    let mut small_m4_mag = MagazineStack::new("mag_pmag_30", 30);
    assert!(small_m4_mag.push_round(5));
    m4.chamber_ammo = Some(5);
    m4.mag = Some(small_m4_mag);

    let r1 = m4.cycle_fire_shot(&catalog, 1000).expect("shot 1");
    assert_eq!(r1.ammo_id, 5);
    assert!(!r1.bolt_locked_open);
    assert_eq!(m4.chamber_ammo, Some(5));

    // Spoofed rapid fire (< 75 ms at 800 RPM) is rejected cleanly without consuming chamber.
    assert_eq!(
        m4.cycle_fire_shot(&catalog, 1030),
        Err(FireReject::RateLimited)
    );
    assert_eq!(m4.chamber_ammo, Some(5));

    let r2 = m4.cycle_fire_shot(&catalog, 1080).expect("shot 2 (last)");
    assert_eq!(r2.ammo_id, 5);
    assert!(r2.bolt_locked_open);
    assert!(m4.bolt_locked_open);
    assert_eq!(m4.chamber_ammo, None);
    assert_eq!(
        m4.cycle_fire_shot(&catalog, 1200),
        Err(FireReject::EmptyChamber)
    );

    // Tactical reload with a round chambered preserves +1 (30 + 1 = 31 rounds).
    let fresh_30 = MagazineStack::new_filled("mag_pmag_30", 30, 6);
    m4.apply_reload(fresh_30, true, true);
    assert!(!m4.bolt_locked_open);
    assert_eq!(m4.chamber_ammo, Some(6));
    assert_eq!(m4.mag.as_ref().map(MagazineStack::len), Some(29));

    let second_30 = MagazineStack::new_filled("mag_pmag_30", 30, 5);
    let ejected = m4.apply_reload(second_30, false, true).expect("old mag");
    assert_eq!(ejected.len(), 29);
    assert_eq!(m4.chamber_ammo, Some(6)); // +1 preserved!
    assert_eq!(m4.mag.as_ref().map(MagazineStack::len), Some(30));

    // AK-12 has NO bolt hold open after firing its final round.
    let mut ak =
        WeaponInstanceState::from_catalog_default(&catalog, "ak12_2023", None).expect("ak12");
    ak.chamber_ammo = Some(1);
    ak.mag = Some(MagazineStack::new("mag_ak12_30", 30));
    let ak_last = ak.cycle_fire_shot(&catalog, 2000).expect("ak last round");
    assert_eq!(ak_last.ammo_id, 1);
    assert!(!ak_last.bolt_locked_open);
    assert!(!ak.bolt_locked_open);
    assert_eq!(ak.wear.shots_fired_total, 1);
}

#[test]
fn anti_dupe_pack_session_preserves_total_rounds_under_tampering_and_fast_spoof() {
    let catalog = load_catalog();
    let mag_nonce = 0xAA11_BB22_CC33_DD44;
    let box_nonce = 0x1122_3344_5566_7788;

    let mut mag = MagazineStack::new("mag_ak12_30", 30);
    let mut ammo_box = AmmoBoxStack {
        ammo_id: 2, // 545_bs
        count: 30,
        capacity: 30,
    };
    let initial_total = usize::from(ammo_box.count) + mag.len();

    let mut session = ActiveMagPackSession::open(1, 2, mag_nonce, box_nonce, 1_000);

    // 1. Spoofed rapid commit (dt = 100 ms < 320 ms) fails without changing counts.
    assert_eq!(
        session.try_load_one(
            &catalog,
            1_100,
            mag_nonce,
            box_nonce,
            &mut mag,
            &mut ammo_box,
        ),
        Err(PackReject::TooFast)
    );
    assert_eq!(usize::from(ammo_box.count) + mag.len(), initial_total);

    // 2. Valid step at exact MIN_PACK_STEP_MS succeeds and preserves invariant.
    let loaded = session
        .try_load_one(
            &catalog,
            1_000 + MIN_PACK_STEP_MS,
            mag_nonce,
            box_nonce,
            &mut mag,
            &mut ammo_box,
        )
        .expect("valid load step");
    assert_eq!(loaded, 2);
    assert_eq!(mag.len(), 1);
    assert_eq!(ammo_box.count, 29);
    assert_eq!(usize::from(ammo_box.count) + mag.len(), initial_total);

    // 3. Tampering with box_nonce (drop/move/swap mid-session) fails AND closes session.
    assert_eq!(
        session.try_load_one(
            &catalog,
            2_000,
            mag_nonce,
            box_nonce + 1,
            &mut mag,
            &mut ammo_box,
        ),
        Err(PackReject::SlotTampered)
    );
    assert!(!session.is_active());
    assert_eq!(usize::from(ammo_box.count) + mag.len(), initial_total);

    // Even replaying original nonces after tamper is permanently rejected.
    assert_eq!(
        session.try_load_one(
            &catalog,
            3_000,
            mag_nonce,
            box_nonce,
            &mut mag,
            &mut ammo_box,
        ),
        Err(PackReject::SessionClosed)
    );
    assert_eq!(usize::from(ammo_box.count) + mag.len(), initial_total);

    // 4. Fresh session loads cleanly right to exact boundary without overflow/underflow.
    let mut session2 = ActiveMagPackSession::open(1, 2, mag_nonce, box_nonce, 4_000);
    let mut t = 4_000;
    while !ammo_box.is_empty() && !mag.is_full() {
        t += MIN_PACK_STEP_MS;
        let res = session2.try_load_one(&catalog, t, mag_nonce, box_nonce, &mut mag, &mut ammo_box);
        assert_eq!(res, Ok(2));
        assert_eq!(usize::from(ammo_box.count) + mag.len(), initial_total);
    }
    assert_eq!(mag.len(), 30);
    assert_eq!(ammo_box.count, 0);

    // Next load hits BoxEmpty cleanly without underflow.
    t += MIN_PACK_STEP_MS;
    assert_eq!(
        session2.try_load_one(&catalog, t, mag_nonce, box_nonce, &mut mag, &mut ammo_box),
        Err(PackReject::BoxEmpty)
    );

    // With another non-empty box, full mag hits MagFull cleanly without overflow.
    let mut extra_box = AmmoBoxStack {
        ammo_id: 2,
        count: 5,
        capacity: 30,
    };
    t += MIN_PACK_STEP_MS;
    assert_eq!(
        session2.try_load_one(&catalog, t, mag_nonce, box_nonce, &mut mag, &mut extra_box),
        Err(PackReject::MagFull)
    );
    assert_eq!(mag.len(), 30);
    assert_eq!(extra_box.count, 5);
}

#[test]
fn unload_and_caliber_mismatch_preserve_invariant() {
    let catalog = load_catalog();
    let mut mag_545 = MagazineStack::new("mag_ak12_30", 30);
    let mut box_556 = AmmoBoxStack {
        ammo_id: 5, // 556_m855a1 (wrong caliber for ak_545)
        count: 10,
        capacity: 30,
    };
    let mut session = ActiveMagPackSession::open(0, 1, 77, 88, 100);
    assert_eq!(
        session.try_load_one(&catalog, 500, 77, 88, &mut mag_545, &mut box_556),
        Err(PackReject::IncompatibleCaliber)
    );
    assert_eq!(mag_545.len(), 0);
    assert_eq!(box_556.count, 10);

    // Unload 1 round back into matching 5.45 box.
    assert!(mag_545.push_round(1));
    assert!(mag_545.push_round(2));
    let mut box_545_bs = AmmoBoxStack {
        ammo_id: 2,
        count: 4,
        capacity: 30,
    };
    let popped = session
        .try_unload_one(&catalog, 500, 77, 88, &mut mag_545, &mut box_545_bs)
        .expect("unload top 545_bs");
    assert_eq!(popped, 2);
    assert_eq!(mag_545.len(), 1);
    assert_eq!(box_545_bs.count, 5);

    // Next top round is 545_pp (1), which cannot unload into a 545_bs (2) box.
    assert_eq!(
        session.try_unload_one(&catalog, 900, 77, 88, &mut mag_545, &mut box_545_bs),
        Err(PackReject::AmmoMismatch)
    );
    assert_eq!(mag_545.len(), 1);
    assert_eq!(box_545_bs.count, 5);
}

#[test]
fn attach_swap_validates_mount_interface_and_updates_barrel_length() {
    let catalog = load_catalog();
    let m4 =
        WeaponInstanceState::from_catalog_default(&catalog, "m4a1_block2", Some(5)).expect("m4");
    let mut ak =
        WeaponInstanceState::from_catalog_default(&catalog, "ak12_2023", Some(1)).expect("ak12");

    // AK suppressor cannot mount on M4 NATO thread.
    assert_eq!(
        m4.validate_attach_swap(
            &catalog,
            AttachSlotKind::Muzzle,
            Some("muzzle_ak12_suppressor")
        ),
        Err(SwapReject::IncompatibleInterface)
    );

    // Optic cannot mount in Muzzle slot.
    assert_eq!(
        ak.validate_attach_swap(&catalog, AttachSlotKind::Muzzle, Some("optic_1p87")),
        Err(SwapReject::WrongSlot)
    );

    // Mounting AK-12 suppressor extends effective barrel length from 0.86 m to 1.05 m.
    assert!((ak.effective_barrel_len_m(&catalog) - 0.86).abs() < 1e-4);
    let old = ak
        .apply_attach_swap(
            &catalog,
            AttachSlotKind::Muzzle,
            Some("muzzle_ak12_suppressor".to_string()),
        )
        .expect("compatible AK suppressor");
    assert_eq!(old.as_deref(), Some("muzzle_ak12_brake"));
    assert!((ak.effective_barrel_len_m(&catalog) - 1.05).abs() < 1e-4);
    assert!(ak.effective_stats(&catalog).suppressed);
}

#[test]
fn verbal_estimate_keys_span_all_tiers() {
    let mut mag = MagazineStack::new("mag_ak12_30", 30);
    assert_eq!(mag.verbal_estimate_key(), "empty");

    for _ in 0..3 {
        mag.push_round(1);
    }
    assert_eq!(mag.verbal_estimate_key(), "almost_empty");

    for _ in 0..5 {
        mag.push_round(1);
    }
    assert_eq!(mag.verbal_estimate_key(), "under_half");

    for _ in 0..7 {
        mag.push_round(1);
    }
    assert_eq!(mag.verbal_estimate_key(), "about_half");

    for _ in 0..10 {
        mag.push_round(1);
    }
    assert_eq!(mag.verbal_estimate_key(), "over_half");

    for _ in 0..5 {
        mag.push_round(1);
    }
    assert_eq!(mag.verbal_estimate_key(), "full");
}

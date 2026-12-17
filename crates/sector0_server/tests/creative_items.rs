//! Use the same stack builders as the server. Refresh after changing the item
//! catalog with SECTOR0_REFRESH_CREATIVE=1 cargo test -p sector0_server --test creative_items.
use mcrs_minecraft_item_component::{Builtin, PatchEntry};
use mcrs_minecraft_item_stack::{ItemStack, NameLookup, NameTable, write_saved};
use mcrs_minecraft_item_table::ItemTable;
use mcrs_minecraft_resource::ResourceLocation;
use sector0_server::{
    equipment_items as equipment, medical_items as medical, weapon_items as items,
};
use sector0_weapons::WeaponCatalog;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

struct Proxy(ResourceLocation<'static>);
impl NameLookup for Proxy {
    fn id(&self, _: NameTable, _: ResourceLocation<'_>) -> Option<u16> {
        None
    }
    fn name(&self, table: NameTable, _: u16) -> Option<ResourceLocation<'_>> {
        matches!(table, NameTable::Item).then_some(self.0)
    }
}
fn id(s: &ItemStack) -> &str {
    s.patch()
        .iter()
        .find_map(|p| match p {
            PatchEntry::Value(Builtin::CustomData(data)) => data.0.get_string("sector0_item_id"),
            _ => None,
        })
        .expect("missing sector0_item_id")
}

#[test]
fn creative_stacks_match_authoritative_prototypes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let path = root.join("assets/creative_items.json");
    let mut groups = BTreeMap::new();
    let mut add = |category: &str, item: ItemStack, proxy: ResourceLocation<'static>| {
        let name = id(&item).to_owned();
        let data = write_saved(item.as_template(), &Proxy(proxy)).unwrap();
        let mut saved = serde_json::to_value(data).unwrap();
        let custom = &mut saved["components"]["minecraft:custom_data"];
        assert_eq!(custom["sector0_item_id"], name);
        if custom.get("sector0_nonce").is_some() {
            // The client allocates the real nonce when opening its own catalog.
            custom["sector0_nonce"] = Value::from(i64::MAX);
        }
        let list = groups.entry(category.to_owned()).or_insert_with(Vec::new);
        assert!(
            root.join(format!(
                "client/src/main/resources/assets/sector0/items/{name}.json"
            ))
            .is_file(),
            "{name}"
        );
        list.push(saved);
    };
    for &key in equipment::ALL_EQUIPMENT_ITEM_IDS {
        add(
            "equipment",
            equipment::build_equipment_stack(key),
            equipment::equipment_proxy(key).unwrap(),
        );
    }
    for &key in medical::ALL_MEDICAL_AND_PROVISION_IDS {
        add(
            "medical",
            medical::build_medical_or_provision_stack_offline(
                key,
                medical::default_initial_charges(key),
            )
            .unwrap(),
            medical::proxy_item_resource(key).unwrap(),
        );
    }
    let catalog =
        WeaponCatalog::load_from_json(include_str!("../../../assets/weapons/weapons_catalog.json"))
            .unwrap();
    let table = ItemTable::leak([]);
    let mut stacks = items::build_weapons_loadout_stacks(&catalog, &table);
    for &key in items::ALL_WEAPON_SYSTEM_ITEM_IDS {
        // The kit only contains one loading per caliber. Creative exposes each
        // supported cartridge as a distinct, fully populated stack.
        if items::is_ammo_box_id(key) {
            let box_def = catalog
                .ammo_box(key)
                .unwrap_or_else(|| panic!("missing ammo box {key}"));
            assert!(!box_def.supported_ammo_ids.is_empty(), "{key}");
            for &ammo_id in &box_def.supported_ammo_ids {
                assert_eq!(items::ammo_box_id_for_ammo(ammo_id), Some(key));
                let box_stack = sector0_weapons::AmmoBoxStack {
                    ammo_id,
                    count: box_def.capacity,
                    capacity: box_def.capacity,
                };
                let stack = items::build_ammo_box_stack_catalog(key, box_stack, 1, &catalog, &table)
                    .unwrap_or_else(|| panic!("failed to build ammo box stack {key}"));
                add("weapons", stack, items::weapon_proxy_item_resource(key).unwrap());
            }
            continue;
        }
        let item = if let Some(i) = stacks.iter().position(|s| id(s) == key) {
            stacks.remove(i)
        } else if items::is_weapon_id(key) {
            let w_def = catalog
                .weapon(key)
                .unwrap_or_else(|| panic!("missing weapon {key}"));
            let default_ammo = catalog
                .ammo
                .iter()
                .find(|a| a.caliber == w_def.caliber)
                .map(|a| a.ammo_id);
            let state = sector0_weapons::WeaponInstanceState::from_catalog_default(
                &catalog,
                key,
                default_ammo,
            )
            .unwrap_or_else(|| panic!("failed to build weapon {key}"));
            items::build_weapon_stack_catalog(&state, 1, &catalog, &table)
                .unwrap_or_else(|| panic!("failed to build weapon stack {key}"))
        } else if items::is_magazine_id(key) {
            let att = catalog
                .attachment(key)
                .unwrap_or_else(|| panic!("missing magazine {key}"));
            let default_ammo = catalog
                .ammo
                .iter()
                .find(|a| catalog.mag_accepts_ammo(key, a.ammo_id))
                .map(|a| a.ammo_id)
                .unwrap_or(items::AMMO_ID_545_PP);
            let mag = sector0_weapons::MagazineStack::new_filled(key, att.capacity, default_ammo);
            items::build_magazine_stack_catalog(&mag, 1, &catalog, &table)
                .unwrap_or_else(|| panic!("failed to build mag stack {key}"))
        } else {
            items::build_attachment_stack_offline(key, 1).unwrap_or_else(|| panic!("{key}"))
        };
        add(
            "weapons",
            item,
            items::weapon_proxy_item_resource(key).unwrap(),
        );
    }
    let expected = serde_json::to_value(&groups).unwrap();
    if std::env::var("SECTOR0_REFRESH_CREATIVE").as_deref() == Ok("1") {
        std::fs::write(
            &path,
            serde_json::to_string_pretty(&expected).unwrap() + "\n",
        )
        .unwrap();
    }
    let actual = std::fs::read_to_string(path).unwrap_or_else(|_| "null".to_owned());
    assert_eq!(serde_json::from_str::<Value>(&actual).unwrap(), expected);
}

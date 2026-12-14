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
    let mut stacks = items::build_weapons_loadout_stacks(&catalog, &ItemTable::leak([]));
    for &key in items::ALL_WEAPON_SYSTEM_ITEM_IDS {
        let item = if let Some(i) = stacks.iter().position(|s| id(s) == key) {
            stacks.remove(i)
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

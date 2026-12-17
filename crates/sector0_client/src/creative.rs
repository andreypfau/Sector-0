//! Sector-0 shortcuts to the native creative grids. Keep mcrs responsible for
//! player slots, wheel, drag, hotbar keys, tooltips and network transactions.
use bevy::{input::mouse::MouseButtonInput, prelude::*};
use mcrs_minecraft_client_gui::{
    click_state::InventoryClickSystems, creative_screen_plugin::CreativeContentSystems,
    creative_screen_state::CreativeScreenState, creative_tab_content::CreativeTabContent,
    loaded_creative_report::LoadedCreativeReport,
};
use mcrs_minecraft_creative_report::CreativeReport;
use mcrs_minecraft_font::Font as GuiFont;
use mcrs_minecraft_gui_primitives::{draw_str_without_shadow, point};
use mcrs_minecraft_gui_scene::{
    GuiBand, GuiLayer, GuiPhase, GuiPointer, GuiQuad, GuiSize, QuadSink, spawn_layer,
};
use mcrs_minecraft_gui_screen::TopScreen;
use mcrs_minecraft_inventory_client::CreativeScreen;
use mcrs_minecraft_item_component::CustomData;
use mcrs_minecraft_menu_geometry::{CreativeGeometry, CreativeTabIndex};
use mcrs_minecraft_nbt::tag::NbtTag;
use serde_json::Value;
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Resource)]
struct NextInstance(i64);

// The JSON reader stores small integers as Byte, and byte arrays as lists.
// Rehydrate when the native creative grid creates the actual stack, before
// mcrs compares its components and serializes the slot for the server.
fn instantiate(
    on: On<Insert<CustomData>>,
    mut stacks: Query<&mut CustomData>,
    mut next: ResMut<NextInstance>,
) {
    let Ok(mut data) = stacks.get_mut(on.entity) else {
        return;
    };
    if data.0.get_byte("sector0_template") != Some(1) {
        return;
    }
    data.0
        .child_tags
        .retain(|(key, _)| key != "sector0_template");
    for (key, tag) in &mut data.0.child_tags {
        match key.as_str() {
            "sector0_nonce" => {
                *tag = NbtTag::Long(next.0);
                next.0 = next.0.wrapping_add(1).max(1);
            }
            "sector0_med_charges" | "sector0_med_max_charges" | "sector0_shots_total" => {
                match tag {
                    NbtTag::Byte(n) => *tag = NbtTag::Int(i32::from(*n)),
                    NbtTag::Short(n) => *tag = NbtTag::Int(i32::from(*n)),
                    _ => {}
                }
            }
            "sector0_mag_rounds" => {
                if let NbtTag::List(values) = tag
                    && let Some(bytes) = values
                        .iter()
                        .map(|n| n.extract_byte().map(|v| v as u8))
                        .collect::<Option<Vec<_>>>()
                {
                    *tag = NbtTag::ByteArray(bytes.into_boxed_slice());
                }
            }
            _ => {}
        }
    }
}

const GROUPS: [(&str, &str, &str); 3] = [
    ("tools_and_utilities", "equipment", "Техника"),
    ("combat", "weapons", "Оружие"),
    ("food_and_drinks", "medical", "Припасы"),
];
fn tab_for(key: &str) -> Option<CreativeTabIndex> {
    CreativeTabIndex::all().find(|i| i.tab().id.path() == key)
}
fn extend_report(mut base: Value) -> Result<CreativeReport, String> {
    let mut catalog: Value =
        serde_json::from_str(include_str!("../../../assets/creative_items.json"))
            .map_err(|e| e.to_string())?;
    for (tab, group, _) in GROUPS {
        let entries = catalog
            .get_mut(group)
            .and_then(Value::as_array_mut)
            .ok_or(group)?;
        for item in entries.iter_mut() {
            let data = item
                .pointer_mut("/components/minecraft:custom_data")
                .ok_or(group)?;
            if data.get("sector0_nonce").is_some() || data.get("sector0_med_charges").is_some() {
                data["sector0_template"] = 1.into();
            }
        }
        for field in ["tab_list", "search_list"] {
            let list = base
                .pointer_mut(&format!("/tabs/minecraft:{tab}/{field}"))
                .and_then(Value::as_array_mut)
                .ok_or(tab)?;
            list.splice(0..0, entries.iter().cloned());
        }
    }
    CreativeReport::read(&serde_json::to_vec(&base).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())
}
// A portable build may have only the embedded vanilla report. The pinned
// vanilla report has no item feature overrides.
fn embedded_base(report: &CreativeReport) -> Value {
    use mcrs_minecraft_creative_report::ListKind;
    let mut base = serde_json::json!({"tabs":{},"item_features":{}});
    for tab in report.tabs() {
        base["tabs"][tab.id().to_string()] = serde_json::json!({
           "needs_operator":tab.needs_operator(),
           "tab_list":tab.list(ListKind::TabList).stacks(),
           "search_list":tab.list(ListKind::SearchList).stacks(),
        });
    }
    base
}
pub fn install(app: &mut App, assets: &Path) {
    app.add_plugins(crate::inventory_gear::Sector0InventoryGearPlugin);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as i64;
    let base = std::fs::read(assets.join("mcrs/reports/creative_tabs.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .or_else(|| {
            app.world()
                .get_resource::<LoadedCreativeReport>()?
                .0
                .as_ref()
                .map(embedded_base)
        });
    let Some(base) = base else {
        tracing::error!("Missing creative report");
        return;
    };
    match extend_report(base) {
        Err(reason) => tracing::error!(%reason,"Cannot load Sector-0 creative catalog"),
        Ok(report) => {
            app.insert_resource(LoadedCreativeReport(Some(report)))
                .insert_resource(NextInstance(nonce.max(1)))
                .add_observer(instantiate)
                .add_systems(Startup, spawn_layer::<Shortcuts>)
                .add_systems(
                    Update,
                    select_group
                        .after(CreativeContentSystems)
                        .before(InventoryClickSystems)
                        .run_if(any_match_filter::<(With<CreativeScreen>, With<TopScreen>)>),
                )
                .add_systems(
                    PostUpdate,
                    draw_groups.in_set(GuiPhase::Draw).run_if(
                        any_with_component::<CreativeScreen>
                            .or_else(any_component_removed::<CreativeScreen>),
                    ),
                );
        }
    }
}
#[derive(Component, Default)]
#[require(GuiLayer = GuiLayer::new(GuiBand::Screen,5))]
struct Shortcuts;
fn bounds(size: GuiSize, row: i32) -> IRect {
    let window = point(CreativeGeometry::window(size.width, size.height));
    let p = IVec2::new((window.x - 59).max(0), window.y + 8 + row * 19);
    IRect::from_corners(p, p + IVec2::new(56, 18))
}
pub(crate) fn select_group(
    size: Res<GuiSize>,
    pointer: Res<GuiPointer>,
    keys: Res<ButtonInput<MouseButton>>,
    mut mouse: ResMut<Messages<MouseButtonInput>>,
    mut state: ResMut<CreativeScreenState>,
    content: Res<CreativeTabContent>,
) {
    if !keys.just_pressed(MouseButton::Left) {
        return;
    }
    for (i, (tab, _, _)) in GROUPS.iter().enumerate() {
        if bounds(*size, i as i32 + 1).contains(point(pointer.point()))
            && let Some(index) = tab_for(tab)
        {
            // A shortcut sits outside the container. Don't send an outside-slot
            // press to mcrs, which would drop the carried stack into the world.
            let other: Vec<_> = mouse
                .drain()
                .filter(|e| e.button != MouseButton::Left)
                .collect();
            mouse.write_batch(other);
            state.select(index, &content);
            break;
        }
    }
}
fn draw_groups(
    screens: Query<(), (With<CreativeScreen>, With<TopScreen>)>,
    size: Res<GuiSize>,
    pointer: Res<GuiPointer>,
    state: Res<CreativeScreenState>,
    font: Option<Res<GuiFont>>,
    mut layer: Single<&mut GuiLayer, With<Shortcuts>>,
) {
    let mut out = layer.redraw();
    let Some(font) = font.filter(|_| !screens.is_empty()) else {
        return;
    };
    let rect = bounds(*size, 0);
    out.push(GuiQuad::Fill {
        rect,
        color: 0xf21e241c,
    });
    draw_str_without_shadow(
        &font,
        (rect.min + IVec2::new(5, 5)).as_vec2(),
        "SECTOR-0",
        0xffefe3ba,
        &mut out,
    );
    for (i, (tab, _, label)) in GROUPS.iter().enumerate() {
        let rect = bounds(*size, i as i32 + 1);
        let active = state.selected_tab().id.path() == *tab;
        let hover = rect.contains(point(pointer.point()));
        let color = if hover {
            0xff677553
        } else if active {
            0xff4a5c3c
        } else {
            0xe6262b22
        };
        out.push(GuiQuad::Fill { rect, color });
        if active {
            out.push(GuiQuad::Fill {
                rect: IRect::from_corners(rect.min, IVec2::new(rect.min.x + 2, rect.max.y)),
                color: 0xffffd477,
            });
        }
        draw_str_without_shadow(
            &font,
            (rect.min + IVec2::new(5, 5)).as_vec2(),
            label,
            0xfffff8df,
            &mut out,
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_creative_report::ListKind;
    #[test]
    fn duplicate_grid_picks_get_typed_data_and_distinct_instance_ids() {
        let mut world = World::new();
        world.insert_resource(NextInstance(9_000_000_000));
        world.add_observer(instantiate);
        let source = LoadedCreativeReport::embedded().0.unwrap();
        let report = extend_report(embedded_base(&source)).unwrap();
        let sample = |tab: &str| {
            let stack = &report
                .tab(tab_for(tab).unwrap().tab().id)
                .unwrap()
                .list(ListKind::TabList)
                .stacks()[0];
            CustomData(
                stack
                    .get_compound("components")
                    .unwrap()
                    .get_compound("minecraft:custom_data")
                    .unwrap()
                    .clone(),
            )
        };
        let a = world.spawn(sample("combat")).id();
        let b = world.spawn(sample("combat")).id();
        let med = world.spawn(sample("food_and_drinks")).id();
        let first = &world.get::<CustomData>(a).unwrap().0;
        assert_eq!(first.get_long("sector0_nonce"), Some(9_000_000_000));
        assert_ne!(first, &world.get::<CustomData>(b).unwrap().0);
        assert!(matches!(
            first.get("sector0_mag_rounds"),
            Some(NbtTag::ByteArray(_))
        ));
        assert!(
            world
                .get::<CustomData>(med)
                .unwrap()
                .0
                .get_int("sector0_med_charges")
                .is_some()
        );
        let copy = world.spawn(CustomData(first.clone())).id();
        assert_eq!(world.get::<CustomData>(a), world.get::<CustomData>(copy));
    }
    #[test]
    fn creative_keeps_vanilla_and_adds_sector_items_in_grid_and_search() {
        let source = LoadedCreativeReport::embedded().0.unwrap();
        let report = extend_report(embedded_base(&source)).unwrap();
        for kind in [ListKind::TabList, ListKind::SearchList] {
            for (key, _, count) in [
                ("tools_and_utilities", "equipment", 31),
                ("combat", "weapons", 89),
                ("food_and_drinks", "medical", 16),
            ] {
                let tab = tab_for(key).unwrap().tab();
                let before = source.tab(tab.id).unwrap().list(kind).stacks();
                let after = report.tab(tab.id).unwrap().list(kind).stacks();
                assert_eq!(after.len(), before.len() + count);
                assert!(after.ends_with(before));
                if key == "tools_and_utilities" {
                    assert_eq!(
                        serde_json::to_value(&after[0]).unwrap()["components"]["minecraft:item_model"],
                        "sector0:tactical_radio"
                    );
                }
            }
        }
    }
}

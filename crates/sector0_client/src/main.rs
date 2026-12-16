#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use bevy::app::ScheduleRunnerPlugin;
use bevy::asset::AssetPlugin;
use bevy::asset::io::AssetSourceId;
use bevy::asset::io::file::FileAssetReader;
use bevy::log::LogPlugin;
use bevy::prelude::*;
use bevy::render::RenderPlugin;
use bevy::render::render_resource::WgpuFeatures;
use bevy::render::settings::WgpuSettings;
use bevy::window::{
    CompositeAlphaMode, ExitCondition, MonitorSelection, WindowPosition, WindowResolution,
};
use bevy::winit::WinitPlugin;
use mcrs_minecraft_assets::packs::PackRoots;
use mcrs_minecraft_client::config::{Knobs, MAX_VIEW_DISTANCE, TerrainLimits};
use mcrs_minecraft_client::game_directory::{GameDirectory, Platform};
use mcrs_minecraft_client::{
    ClientCorePlugins, ClientPlugins, ClientTerrainPlugin, offscreen, screenshot, sky, vanilla,
    window_options,
};
use mcrs_minecraft_client_gui::menu_plugin::MenuPlugin;
use mcrs_minecraft_client_gui::menu_screens_plugin::MenuScreensPlugin;
use mcrs_minecraft_client_world::asset_source::asset_source;
use mcrs_minecraft_client_world::local_player;
use mcrs_minecraft_client_world::player;
use mcrs_minecraft_client_world::registries::ClientRegistriesPlugin;
use mcrs_minecraft_datapack::DirectoryPacks;
use mcrs_minecraft_dimension_environment::dimension_type::DimensionTypeFile;
use mcrs_minecraft_dimension_environment::environment::WeatherLevel;
use mcrs_minecraft_environment::AdvanceTime;
use mcrs_minecraft_mesh::SECTION_SIZE;
use mcrs_minecraft_network::client::{ClientNetworkPlugin, JoinRequest};
use sector0_client::audio::Sector0AudioPlugin;
use sector0_client::infantry::Sector0InfantryPlugin;
use sector0_client::menu::Sector0MenuPlugin;
use sector0_client::protocol_bridge::{SECTOR0_GAME_CLIENTBOUND, Sector0ProtocolPlugin};
use sector0_client::qa_bridge::Sector0QaBridgePlugin;
use sector0_client::render::Sector0GraphicsPlugin;
use sector0_client::tactical::Sector0TacticalPlugin;
use sector0_client::tactical::radio_ew::Sector0ServerIp;
use sector0_client::vehicle::Sector0VehiclePlugin;

struct CliArgs {
    server: Option<String>,
    username: String,
    view_distance: Option<u8>,
    options_file: Option<PathBuf>,
    offscreen: Option<UVec2>,
    qa_port: Option<u16>,
    qa_benchmark_seconds: Option<u32>,
    muted: bool,
    qa_audio: bool,
    look: Option<(f32, f32)>,
    workspace_root: PathBuf,
}

impl CliArgs {
    fn parse() -> Self {
        let mut server = None;
        let mut username = "Player375".to_owned();
        let mut view_distance: Option<u8> = None;
        let mut options_file = None;
        let mut offscreen = None;
        let mut qa_port = std::env::var("SECTOR0_QA_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok());
        let mut qa_benchmark_seconds = None;
        let mut muted = false;
        let mut qa_audio = false;
        let mut look = None;
        let mut workspace_root = detect_workspace_root();

        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--server" => {
                    if let Some(v) = args.next() {
                        server = Some(v);
                    }
                }
                "--username" => {
                    if let Some(v) = args.next() {
                        username = v;
                    }
                }
                "--view-distance" => {
                    if let Some(v) = args.next()
                        && let Ok(parsed) = v.parse::<u8>()
                    {
                        view_distance = Some(parsed.clamp(2, MAX_VIEW_DISTANCE));
                    }
                }
                "--options-file" => {
                    if let Some(v) = args.next() {
                        options_file = Some(PathBuf::from(v));
                    }
                }
                "--offscreen" => {
                    if let Some(v) = args.next()
                        && let Some((w, h)) = v.split_once('x')
                        && let (Ok(w), Ok(h)) = (w.parse::<u32>(), h.parse::<u32>())
                        && w > 0
                        && h > 0
                    {
                        offscreen = Some(UVec2::new(w, h));
                    }
                }
                "--qa-port" => {
                    if let Some(v) = args.next()
                        && let Ok(p) = v.parse::<u16>()
                    {
                        qa_port = Some(p);
                    }
                }
                "--qa-benchmark-seconds" => {
                    qa_benchmark_seconds =
                        Some(args.next().and_then(|s| s.parse().ok()).unwrap_or_default());
                }
                "--muted" => muted = true,
                "--qa-audio" => qa_audio = true,
                "--look" => {
                    if let Some(v) = args.next()
                        && let Some((yaw, pitch)) = v.split_once(',')
                        && let (Ok(yaw), Ok(pitch)) = (yaw.parse::<f32>(), pitch.parse::<f32>())
                        && yaw.is_finite()
                        && pitch.is_finite()
                    {
                        look = Some((yaw, pitch));
                    }
                }
                "--root" => {
                    if let Some(v) = args.next() {
                        workspace_root = PathBuf::from(v);
                    }
                }
                _ => {}
            }
        }

        Self {
            server,
            username,
            view_distance,
            options_file,
            offscreen,
            qa_port,
            qa_benchmark_seconds,
            muted,
            qa_audio,
            look,
            workspace_root,
        }
    }
}

fn resolve_mcrs_asset_path() -> Option<String> {
    if let Ok(explicit) = std::env::var("MCRS_ASSETS")
        && Path::new(&explicit).join("mcrs").is_dir()
    {
        return Some(explicit);
    }
    if Path::new("assets/mcrs").is_dir() {
        return None;
    }
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".cargo")))
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cargo")));
    if let Some(checkouts) = cargo_home.map(|h| h.join("git/checkouts"))
        && let Ok(repos) = std::fs::read_dir(checkouts)
    {
        for repo in repos.flatten() {
            if repo.file_name().to_string_lossy().starts_with("mcrs-")
                && let Ok(revs) = std::fs::read_dir(repo.path())
            {
                for rev in revs.flatten() {
                    let assets = rev.path().join("assets");
                    if assets.join("mcrs").is_dir() {
                        return Some(assets.display().to_string());
                    }
                }
            }
        }
    }
    None
}

fn detect_workspace_root() -> PathBuf {
    if let Ok(cwd) = std::env::current_dir()
        && cwd.join("assets").join("vehicles").is_dir()
    {
        return cwd;
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn resolve_server_addr(addr: &str) -> Option<SocketAddr> {
    if let Ok(sock) = addr.parse::<SocketAddr>() {
        return Some(sock);
    }
    addr.to_socket_addrs().ok()?.next()
}

fn terrain_limits(view_distance: u8) -> TerrainLimits {
    let vd = view_distance.min(MAX_VIEW_DISTANCE);
    TerrainLimits {
        arena_scale: 4,
        groups: 1 << 23,
        sections: 1 << 19,
        tint_span: (2 * (u32::from(vd) + 2) + 1) * SECTION_SIZE as u32,
    }
}

fn default_options_file() -> Option<PathBuf> {
    GameDirectory::pick(Platform::current(), |key| std::env::var_os(key))
        .map(|gd| gd.options_file())
}

fn qa_frame_interval(local_debug: bool, value: Option<&str>) -> std::time::Duration {
    match value.and_then(|s| s.parse::<u64>().ok()) {
        Some(rate @ (30 | 60 | 144)) if local_debug => {
            std::time::Duration::from_nanos(1_000_000_000 / rate)
        }
        _ => offscreen::OFFSCREEN_FRAME,
    }
}

#[test]
fn benchmark_profile_requires_isolated_settings_and_a_local_session() {
    let local: SocketAddr = ([127, 0, 0, 1], 12345).into();
    let other: SocketAddr = ([192, 0, 2, 1], 12345).into();
    let tmp = Path::new("tmp/qa-display.json");
    for (addr, port, opts, seconds) in [
        (None, Some(1), Some(tmp), 200),
        (Some(other), Some(1), Some(tmp), 200),
        (Some(local), None, Some(tmp), 200),
        (Some(local), Some(1), None, 200),
        (Some(local), Some(1), Some(tmp), 0),
        (Some(local), Some(1), Some(tmp), 3601),
    ] {
        assert!(!benchmark_permitted(addr, port, opts, seconds));
    }
    assert!(benchmark_permitted(Some(local), Some(1), Some(tmp), 200));
}

#[test]
fn frame_interval_override_only_accepts_local_qa_rates() {
    for rate in [30_u32, 60, 144] {
        let value = rate.to_string();
        assert_eq!(
            qa_frame_interval(true, Some(&value)).as_nanos(),
            1_000_000_000 / u128::from(rate)
        );
        assert_eq!(
            qa_frame_interval(false, Some(&value)),
            offscreen::OFFSCREEN_FRAME
        );
    }
    for value in [None, Some("0"), Some("abc"), Some("9999")] {
        assert_eq!(qa_frame_interval(true, value), offscreen::OFFSCREEN_FRAME);
    }
}

fn benchmark_permitted(
    address: Option<SocketAddr>,
    port: Option<u16>,
    options: Option<&Path>,
    seconds: u32,
) -> bool {
    address.is_some_and(|s| s.ip().is_loopback())
        && port.is_some_and(|p| p > 0)
        && options
            .and_then(Path::file_name)
            .is_some_and(|file| file == "qa-display.json")
        && (1..=3600).contains(&seconds)
}

fn main() -> AppExit {
    let cli = CliArgs::parse();
    let server_addr = match cli.server.as_deref() {
        Some(raw) => match resolve_server_addr(raw) {
            Some(addr) => Some(addr),
            None => {
                eprintln!("error: could not resolve server address '{raw}'");
                return AppExit::error();
            }
        },
        None => None,
    };

    if let Some(seconds) = cli.qa_benchmark_seconds
        && (!cfg!(debug_assertions)
            || cli.offscreen.is_some()
            || std::env::var("SECTOR0_QA_LOCAL").as_deref() != Ok("1")
            || !benchmark_permitted(
                server_addr,
                cli.qa_port,
                cli.options_file.as_deref(),
                seconds,
            ))
    {
        eprintln!("error: benchmark needs a local debug QA session and separate qa-display.json");
        return AppExit::error();
    }

    let options_file = cli.options_file.clone().or_else(default_options_file);
    let mut knob_pairs: Vec<(String, String)> = vec![("USERNAME".to_owned(), cli.username.clone())];
    if let Some(ref srv) = cli.server {
        knob_pairs.push(("SERVER".to_owned(), srv.clone()));
    }
    // Pass `VIEW` (not `VIEW_DISTANCE`) only when explicitly requested on CLI so persisted
    // `options.json` view distance (including 50 chunks) is respected across restarts.
    if let Some(vd) = cli.view_distance {
        knob_pairs.push(("VIEW".to_owned(), vd.to_string()));
    }
    if let Some(size) = cli.offscreen {
        knob_pairs.push(("OFFSCREEN".to_owned(), format!("{}x{}", size.x, size.y)));
    }
    let shots = std::env::var_os("MCRS_SCREENSHOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| cli.workspace_root.join("screenshots"));
    knob_pairs.push((
        "SCREENSHOT_DIR".to_owned(),
        shots.to_string_lossy().into_owned(),
    ));
    let knobs = Knobs::new(knob_pairs, false, options_file);

    let data_pack = match mcrs_minecraft_client_jar::vanilla_data(
        &mcrs_minecraft_client_jar::ClientJar::InstalledOrDownloaded,
        None,
        &mcrs_minecraft_client_jar::Progress::default(),
    ) {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("error: vanilla data pack unavailable: {err}");
            return AppExit::error();
        }
    };

    let assets = resolve_mcrs_asset_path().unwrap_or_else(|| AssetPlugin::default().file_path);
    let wgpu = WgpuSettings {
        features: WgpuFeatures::TIMESTAMP_QUERY,
        ..default()
    };

    let mut app = App::new();
    app.insert_resource(knobs.clone());
    app.register_asset_source(
        AssetSourceId::Default,
        asset_source(&PackRoots {
            assets: assets.clone(),
            vanilla: data_pack.clone(),
        }),
    );
    vanilla::register(&mut app);
    sector0_client::item_pack::install(&mut app);

    let window_resolution = match cli.offscreen {
        Some(size) => WindowResolution::new(size.x, size.y).with_scale_factor_override(1.0),
        None => WindowResolution::new(1280, 720),
    };
    let defaults = DefaultPlugins
        .set(AssetPlugin {
            file_path: assets.clone(),
            ..default()
        })
        .set(RenderPlugin {
            render_creation: wgpu.into(),
            ..default()
        })
        .set(LogPlugin::default())
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: match cli.server.as_deref() {
                    _ if cli.qa_benchmark_seconds.is_some() => {
                        "Sector-0 · QA · Замер кадров".to_owned()
                    }
                    Some(s) => format!("Sector-0 Rust Client — {s}"),
                    None => "Sector-0 Rust Client".to_owned(),
                },
                mode: window_options::window_mode(knobs.fullscreen()),
                position: WindowPosition::Centered(MonitorSelection::Primary),
                resolution: window_resolution,
                present_mode: window_options::present_mode(knobs.vsync()),
                composite_alpha_mode: CompositeAlphaMode::Opaque,
                ..default()
            }),
            exit_condition: if cli.offscreen.is_some() {
                ExitCondition::DontExit
            } else {
                ExitCondition::OnAllClosed
            },
            ..default()
        });

    let local_debug = cfg!(debug_assertions)
        && cli.offscreen.is_some()
        && cli.qa_port.is_some()
        && server_addr.is_some_and(|addr| addr.ip().is_loopback())
        && std::env::var("SECTOR0_QA_POSE").as_deref() == Ok("1");
    if cli.offscreen.is_some() {
        let interval =
            qa_frame_interval(local_debug, std::env::var("SECTOR0_QA_FPS").ok().as_deref());
        app.add_plugins(
            defaults
                .disable::<WinitPlugin>()
                .add(ScheduleRunnerPlugin::run_loop(interval)),
        );
    } else {
        app.add_plugins(defaults);
    }

    app.add_plugins(
        ClientPlugins(knobs.clone())
            .build()
            // Sector-0 uses Q/E for tactical leaning; world_interact rebinds item drop to Backspace.
            .disable::<mcrs_minecraft_client::hand_keys_plugin::HandKeysPlugin>()
            .add_before::<sky::SkyPlugin>(
                mcrs_minecraft_client_gui::slot_icon_plugin::SlotIconPlugin,
            )
            .add_before::<sky::SkyPlugin>(knobs.gui())
            .add_before::<sky::SkyPlugin>(mcrs_minecraft_gui_screen::GuiScreenPlugin)
            .add_before::<sky::SkyPlugin>(mcrs_minecraft_gui_render::GuiRenderPlugin)
            .add(screenshot::ScreenshotPlugin),
    )
    .init_resource::<mcrs_minecraft_gui_atlas::StitchRequests>()
    .add_systems(
        First,
        mcrs_minecraft_client::show_world.run_if(
            any_match_filter::<Added<player::Player>>
                .or_else(any_component_removed::<player::Player>),
        ),
    )
    .add_systems(
        Update,
        mcrs_minecraft_client::load_gui_atlas.run_if(not(resource_exists::<
            mcrs_minecraft_gui_atlas::GuiAtlasLayout,
        >)),
    );

    if cli.offscreen.is_some() {
        app.add_plugins(offscreen::OffscreenPlugin);
    }

    let effective_vd = cli
        .view_distance
        .unwrap_or_else(|| knobs.view_distance())
        .clamp(2, MAX_VIEW_DISTANCE);
    let join = server_addr.map(|server| JoinRequest {
        server,
        username: cli.username.clone(),
        profile_id: None,
        view_distance: effective_vd,
    });

    app.add_plugins(
        ClientCorePlugins { join }
            .set(ClientNetworkPlugin {
                holds_vanilla_pack: true,
                play: Some(SECTOR0_GAME_CLIENTBOUND),
            })
            .set(ClientRegistriesPlugin {
                defer_definitions: true,
                local_corpus: Some(DirectoryPacks::new(
                    FileAssetReader::get_base_path().join(&assets),
                    data_pack.clone(),
                )),
            }),
    );

    // Enable native mcrs pause/options/video/controls menus + 36-slot inventory screen,
    // while keeping Sector-0's custom HUD instead of vanilla hearts/food.
    app.init_resource::<mcrs_minecraft_client_world::screen::Screen>()
        .add_plugins((
            mcrs_minecraft_client_gui::hud_visibility::HudVisibilityPlugin,
            mcrs_minecraft_client_gui::crosshair::CrosshairPlugin,
            mcrs_minecraft_client_gui::inventory_clicks::InventoryClicksPlugin,
            mcrs_minecraft_client_gui::creative_screen_plugin::CreativeScreenPlugin,
            mcrs_minecraft_client_gui::inventory_figure::InventoryFigurePlugin,
            mcrs_minecraft_client_gui::chat_input::ChatScreenPlugin,
            mcrs_minecraft_client_gui::chat::ChatDrawPlugin,
            MenuPlugin,
            MenuScreensPlugin {
                preselected_world: None,
                utc_offset: time::UtcOffset::UTC,
                singleplayer: false,
            },
        ))
        .insert_resource(AdvanceTime(true))
        .insert_resource(WeatherLevel::default())
        .add_plugins(ClientTerrainPlugin(terrain_limits(MAX_VIEW_DISTANCE)));

    sector0_client::creative::install(&mut app, &FileAssetReader::get_base_path().join(&assets));
    // Sector-0 native Rust subsystems (zero fork of mcrs!).
    let assets_root = cli.workspace_root.join("assets");
    let sounds_root = Path::new(&cli.workspace_root)
        .join("client")
        .join("src")
        .join("main")
        .join("resources")
        .join("assets")
        .join("sector0")
        .join("sounds");

    let initial_ip = server_addr
        .map(|s| s.ip())
        .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
    if local_debug
        && cli.qa_audio
        && !cli.muted
        && let Some(path) = cli.options_file.as_deref()
    {
        sector0_client::audio::qa_mix::install(&mut app, path);
    }
    app.insert_resource(Sector0ServerIp(initial_ip))
        .add_plugins((
            Sector0MenuPlugin {
                default_server: cli
                    .server
                    .clone()
                    .unwrap_or_else(|| "127.0.0.1:25565".to_owned()),
                default_username: cli.username.clone(),
                auto_connect: server_addr.is_some(),
            },
            Sector0ProtocolPlugin,
            Sector0VehiclePlugin {
                assets_root: Some(assets_root.clone()),
            },
            Sector0InfantryPlugin {
                assets_root: Some(assets_root.clone()),
            },
            Sector0TacticalPlugin,
            Sector0GraphicsPlugin { assets_root },
            Sector0AudioPlugin {
                sounds_root,
                muted: cli.muted
                    || (cli.offscreen.is_some() && !(cli.qa_port.is_some() && cli.qa_audio)),
            },
        ));

    if let Some(seconds) = cli.qa_benchmark_seconds {
        sector0_client::qa_bridge::install_benchmark(&mut app, seconds);
    }
    if let Some(qa_port) = cli.qa_port {
        if local_debug {
            app.init_resource::<sector0_client::render::geo_gbuffer::PoseProbe>();
        }
        app.add_plugins(Sector0QaBridgePlugin { port: qa_port });
    }
    if let Some((yaw, pitch)) = cli.look {
        app.insert_resource(local_player::LookOverride { yaw, pitch });
    }

    // Keep compiler aware of DimensionTypeFile import if needed for future env queries.
    let _ = std::any::TypeId::of::<DimensionTypeFile>();

    app.run()
}

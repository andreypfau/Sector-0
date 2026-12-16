#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

use std::path::{Path, PathBuf};

use bevy_app::{App, AppExit, Plugin, PluginGroup, Update};
use bevy_ecs::error::{BevyError, ErrorContext, FallbackErrorHandler, Severity};
use bevy_ecs::message::MessageWriter;
use bevy_ecs::resource::Resource;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_ecs::system::{Res, ResMut};
use bevy_log::{Level, LogPlugin, tracing_subscriber};
use mcrs_minecraft_client_jar::{Directory, Progress, RELEASE, candidates, locate};
use mcrs_minecraft_console::{ConsolePlugin, log_console_answers};
use mcrs_minecraft_engine_server::{
    DimensionWorldsPlugin, EmptyForwardingSecret, ForwardingSecret, NetworkCompressionThreshold,
    ServerCorePlugin, ServerNetworkPlugin, ServerProfile, ShutdownRequest,
};
use mcrs_minecraft_engine_shared::{
    BANLIST_FILE, BanList, OPS_FILE, OpList, WHITELIST_FILE, Whitelist,
};
use mcrs_minecraft_engine_world::world::sub_app::AddDimensionPlugins;
use mcrs_minecraft_lang::{EN_US, Language};
use mcrs_minecraft_server::{MinecraftServerPlugins, VanillaMobBrainPlugin};
use mcrs_minecraft_server_settings::ServerSettings;
use mcrs_minecraft_vanilla_light::LightingPlugin;
use mcrs_minecraft_vanilla_worldgen::WorldGenPlugin;
use sector0_server::Sector0ServerPlugin;

const LOG_FILTER: &str = "sector0_server=info,mcrs_minecraft_server=info,mcrs_minecraft_engine=info,mcrs_minecraft_network=warn";

fn main() -> AppExit {
    // Cap Tokio I/O worker threads on high-core Linux hosts (e.g. 20 vCPUs) so async networking
    // never starves Bevy's tick & worldgen compute pools via excessive context switching.
    let tokio_workers = std::env::var("MCRS_TOKIO_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 6))
                .unwrap_or(4)
        });
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(tokio_workers)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("async runtime failed to start: {error}");
            return AppExit::error();
        }
    };
    let _entered = runtime.enter();
    serve()
}

fn serve() -> AppExit {
    let mut app = App::new();
    app.insert_resource(FallbackErrorHandler(log_instead_of_panic));
    app.add_dimension_plugin(LogInsteadOfPanicPlugin);
    app.add_plugins(LogPlugin {
        filter: log_filter(std::env::var("RUST_LOG").ok().as_deref()),
        level: Level::INFO,
        fmt_layer: |_| {
            Some(Box::new(
                tracing_subscriber::fmt::Layer::default()
                    .with_writer(std::io::stderr)
                    .with_ansi(false),
            ))
        },
        ..Default::default()
    });

    let ops = match OpList::read(Path::new(OPS_FILE)) {
        Ok(ops) => ops,
        Err(error) => {
            bevy_log::error!("{error}");
            return AppExit::error();
        }
    };
    let mut unreadable_proxy_setting = None;
    let settings = ServerSettings::read(
        |name| std::env::var(format!("MCRS_{name}")).ok(),
        |error| {
            if matches!(error.name, "FORWARDING" | "PROXY_UPSTREAMS") {
                unreadable_proxy_setting.get_or_insert(error);
            } else {
                bevy_log::warn!("{error}");
            }
        },
    );
    if let Some(error) = unreadable_proxy_setting {
        bevy_log::error!(
            "MCRS_{}={:?} is not {}; the server does not start",
            error.name,
            error.value,
            error.expected
        );
        return AppExit::error();
    }
    let network = match network(&settings) {
        Ok(network) => network,
        Err(error) => {
            bevy_log::error!("{error}");
            return AppExit::error();
        }
    };

    let defaults = MinecraftServerPlugins::default();
    let asset_path = resolve_mcrs_asset_path();
    let preset = std::env::var("MCRS_WORLD_PRESET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "flat".to_owned());

    let world = world_folder();
    let custom_world = world.is_some();
    // A configured spawn overrides even a returning player's saved
    // dimension and coordinates in mcrs. Only force the in-memory arena.
    let spawn = settings
        .spawn
        .or_else(|| (!custom_world).then_some([0.0, -60.0, 12.0]));

    let server = MinecraftServerPlugins {
        core: ServerCorePlugin {
            compute_threads: settings.compute_threads,
            asset_path,
            ..defaults.core
        },
        worlds: DimensionWorldsPlugin {
            world,
            ops,
            default_op_level: default_op_level_from_env(),
            seed: settings.world_seed,
            preset,
            default_game_mode: settings.default_game_mode,
            spawn,
            ..Default::default()
        },
        world_gen: WorldGenPlugin::default(),
        lighting: LightingPlugin::default(),
        network,
    }
    .with_local_packs(settings.local_packs.iter().cloned())
    .build()
    .disable::<VanillaMobBrainPlugin>();

    app.add_plugins((
        server,
        ConsolePlugin {
            language: english(),
        },
        Sector0ServerPlugin,
    ));
    if custom_world {
        app.add_dimension_plugin(sector0_server::proving_ground::DisableProvingGroundInitPlugin);
    } else {
        app.add_dimension_plugin(sector0_server::proving_ground::EnableProvingGroundQaEwPlugin);
    }
    forward_shutdown_signal(&mut app);
    #[cfg(debug_assertions)]
    sector0_server::qa_local::telemetry::install(&mut app);
    mcrs_minecraft_engine_server::run_server_loop_with(app, |world| {
        log_console_answers(world);
        if let Err(error) =
            world.run_system_cached(sector0_server::net_bridge::filter_pre_game_all_players_packets)
        {
            bevy_log::warn!("failed to filter pre-game outbound packets: {error}");
        }
        #[cfg(debug_assertions)]
        sector0_server::qa_local::telemetry::after_tick(world);
    })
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
            let name = repo.file_name();
            if name.to_string_lossy().starts_with("mcrs-")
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

#[derive(Resource)]
struct ShutdownSignal(tokio::sync::mpsc::Receiver<()>);

fn forward_shutdown_signal(app: &mut App) {
    let (signal_send, signal_recv) = tokio::sync::mpsc::channel(1);
    tokio::spawn(async move {
        shutdown_signal().await;
        let _ = signal_send.send(()).await;
        shutdown_signal().await;
        std::process::exit(1);
    });
    app.insert_resource(ShutdownSignal(signal_recv));
    app.add_systems(Update, request_shutdown.run_if(shutdown_signalled));
}

fn shutdown_signalled(signal: Res<ShutdownSignal>) -> bool {
    !signal.0.is_empty()
}

fn request_shutdown(
    mut signal: ResMut<ShutdownSignal>,
    mut requests: MessageWriter<ShutdownRequest>,
) {
    if signal.0.try_recv().is_ok() {
        requests.write(ShutdownRequest);
    }
}

fn log_instead_of_panic(error: BevyError, context: ErrorContext) {
    match error.severity() {
        Severity::Panic => bevy_ecs::error::error(error, context),
        _ => bevy_ecs::error::match_severity(error, context),
    }
}

#[derive(Clone)]
struct LogInsteadOfPanicPlugin;

impl Plugin for LogInsteadOfPanicPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(FallbackErrorHandler(log_instead_of_panic));
    }
}

fn network(settings: &ServerSettings) -> Result<ServerNetworkPlugin, EmptyForwardingSecret> {
    let defaults = ServerNetworkPlugin::default();
    let mut bind_address = defaults.bind_address;
    #[cfg(debug_assertions)]
    bind_address.set_ip(sector0_server::qa_local::Config::from_env().bind_ip(bind_address.ip()));
    #[cfg(not(debug_assertions))]
    if std::env::var("SECTOR0_QA_LOCAL").ok().as_deref() == Some("climate") && !settings.lan_announce
    {
        bind_address.set_ip(std::net::Ipv4Addr::LOCALHOST.into());
    }
    if let Some(port) = settings.port {
        bind_address.set_port(port);
    }
    let forwarding = settings
        .forwarding
        .then(|| ForwardingSecret::new(&settings.forwarding_secret))
        .transpose()?;
    let profile = resolve_server_profile(
        std::env::var("MCRS_SERVER_PROFILE").ok().as_deref(),
        bind_address.ip().is_loopback(),
        std::env::var_os("SECTOR0_QA_LOCAL").is_some(),
        forwarding.is_some(),
        Path::new(OPS_FILE).exists(),
    );
    Ok(ServerNetworkPlugin {
        bind_address,
        announce_on_lan: settings.lan_announce,
        compression_threshold: settings.compression_threshold.map_or_else(
            NetworkCompressionThreshold::default,
            NetworkCompressionThreshold,
        ),
        accepts_transfers: settings.accept_transfers,
        hide_online_players: settings.hide_online_players,
        enable_status: settings.enable_status,
        whitelist: Whitelist::read(Path::new(WHITELIST_FILE)),
        banlist: BanList::read(Path::new(BANLIST_FILE)),
        profile,
        forwarding,
        proxy_upstreams: settings.proxy_upstreams.clone(),
        ..defaults
    })
}

fn english() -> Language {
    let Some(jar) = locate(&candidates(), &RELEASE.jar, &Progress::default()) else {
        bevy_log::warn!("no client jar; the console writes translation keys, not English");
        return Language::default();
    };
    let path = format!("assets/{EN_US}");
    let read = Directory::of(&jar)
        .and_then(|directory| directory.read(&jar, |name| name == path))
        .and_then(|files| {
            let (_, bytes) = files
                .into_iter()
                .next()
                .ok_or_else(|| format!("the client jar holds no {path}"))?;
            Language::from_json(&bytes).map_err(|error| error.to_string())
        });
    read.unwrap_or_else(|error| {
        bevy_log::warn!(%error, "the console writes translation keys, not English");
        Language::default()
    })
}

fn default_op_level_from_env() -> u8 {
    parse_default_op_level(std::env::var("MCRS_DEFAULT_OP_LEVEL").ok().as_deref())
}

fn parse_default_op_level(raw: Option<&str>) -> u8 {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return 0;
    };
    match raw.parse::<u8>() {
        Ok(level) => level.min(4),
        Err(_) => {
            bevy_log::warn!(value = %raw, "invalid MCRS_DEFAULT_OP_LEVEL; using 0");
            0
        }
    }
}

fn resolve_server_profile(
    env_profile: Option<&str>,
    loopback_bind: bool,
    qa_local: bool,
    forwarding: bool,
    has_ops_file: bool,
) -> ServerProfile {
    if let Some(raw) = env_profile.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.eq_ignore_ascii_case("local") {
            return ServerProfile::Local;
        }
        if raw.eq_ignore_ascii_case("public") {
            return ServerProfile::Public;
        }
        bevy_log::warn!(value = %raw, "invalid MCRS_SERVER_PROFILE; expected local or public");
    }
    // Loopback auto-op only affects 127.0.0.1 / ::1 clients and never remote peers.
    if !forwarding && (loopback_bind || qa_local || !has_ops_file) {
        ServerProfile::Local
    } else {
        ServerProfile::Public
    }
}

fn log_filter(rust_log: Option<&str>) -> String {
    rust_log
        .map(str::trim)
        .filter(|filter| !filter.is_empty())
        .unwrap_or(LOG_FILTER)
        .to_owned()
}

fn world_folder() -> Option<PathBuf> {
    if let Some(arg_path) = std::env::args_os().nth(1).map(PathBuf::from) {
        if !arg_path.is_dir() {
            eprintln!("not a world folder: {}", arg_path.display());
            std::process::exit(1);
        }
        return Some(arg_path);
    }
    if let Ok(env_world) = std::env::var("MCRS_WORLD") {
        let trimmed = env_world.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("proving_ground")
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("flat")
        {
            return None;
        }
        let path = PathBuf::from(trimmed);
        if !path.is_dir() {
            eprintln!("MCRS_WORLD is not a world folder: {}", path.display());
            std::process::exit(1);
        }
        return Some(path);
    }
    let default_map = PathBuf::from("worlds/novodonbass");
    if default_map.is_dir() {
        return Some(default_map);
    }
    None
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
                return;
            }
            Err(error) => bevy_log::error!("SIGTERM is not handled: {error}"),
        }
    }
    if let Err(error) = tokio::signal::ctrl_c().await {
        bevy_log::error!("Ctrl+C is not handled: {error}");
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_profile_enables_loopback_ops_for_local_play_and_respects_overrides() {
        assert_eq!(
            resolve_server_profile(None, true, false, false, true),
            ServerProfile::Local
        );
        assert_eq!(
            resolve_server_profile(None, false, false, false, false),
            ServerProfile::Local
        );
        assert_eq!(
            resolve_server_profile(None, false, false, true, false),
            ServerProfile::Public
        );
        assert_eq!(
            resolve_server_profile(Some("public"), true, true, false, false),
            ServerProfile::Public
        );
        assert_eq!(
            resolve_server_profile(Some("local"), false, false, true, true),
            ServerProfile::Local
        );
        assert_eq!(parse_default_op_level(None), 0);
        assert_eq!(parse_default_op_level(Some("2")), 2);
        assert_eq!(parse_default_op_level(Some("9")), 4);
        assert_eq!(parse_default_op_level(Some("bad")), 0);
    }
}

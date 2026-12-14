//! Debug-only server benchmark. TickPace records the duration after this callback
//! returns. Read the preceding sample one callback later instead of measuring
//! client latency or mistaking the runner's 50 ms cadence for processing time.
use super::Config;
use bevy_app::App;
use bevy_ecs::{resource::Resource, world::World};
use mcrs_minecraft_engine_world::tick_pace::{TICK_SAMPLES, TickPace};
use std::fs::File;
use std::io::{self, Write};
use std::sync::{Mutex, mpsc};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const FILE: &str = "qa-ticks.csv";
const HEADER: &str = "tick,callback_unix_ns,callback_elapsed_ns,work_ns,interval_ns\n";

fn enabled(config: &Config, opt_in: Option<&str>) -> bool {
    config.local && opt_in == Some("1")
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct Stamp {
    elapsed_ns: u64,
    unix_ns: u64,
}

struct Row {
    tick: u64,
    stamp: Stamp,
    work_ns: u64,
    interval_ns: Option<u64>,
}

impl Row {
    fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(
            out,
            "{},{},{},{},{}",
            self.tick,
            self.stamp.unix_ns,
            self.stamp.elapsed_ns,
            self.work_ns,
            self.interval_ns.map(|n| n.to_string()).unwrap_or_default()
        )
    }
}

#[derive(Default)]
struct Series {
    tick: u64,
    last_stamp: Option<Stamp>,
    last_interval: Option<u64>,
}

impl Series {
    fn sample(&mut self, pace: &TickPace, now: Stamp) -> Option<Row> {
        // mcrs calls us once after app.update() and dimension output handling.
        // On callback k+1 slot (k-1)%TICK_SAMPLES belongs to completed tick k.
        let tick = self.tick;
        self.tick = self.tick.saturating_add(1);
        let stamp = self.last_stamp.replace(now)?;
        let offset = (tick.checked_sub(1)? % TICK_SAMPLES as u64) as usize;
        let interval_ns = self
            .last_interval
            .replace(now.elapsed_ns.saturating_sub(stamp.elapsed_ns));
        Some(Row {
            tick,
            stamp,
            work_ns: *pace.samples().get(offset)?,
            interval_ns,
        })
    }
}

#[derive(Resource)]
struct Probe {
    origin: Instant,
    series: Mutex<Series>,
    tx: mpsc::SyncSender<Row>,
}

impl Probe {
    fn open() -> io::Result<Self> {
        // Fixed path under the QA server cwd. Never truncate a prior run.
        let mut file = File::create_new(FILE)?;
        file.write_all(HEADER.as_bytes())?;
        let (tx, rx) = mpsc::sync_channel::<Row>(256);
        std::thread::Builder::new()
            .name("sector0-qa-ticks".to_owned())
            .spawn(move || {
                let mut bytes = Vec::with_capacity(128);
                for row in rx {
                    bytes.clear();
                    if let Err(err) = row
                        .write_to(&mut bytes)
                        .and_then(|_| file.write_all(&bytes))
                    {
                        bevy_log::warn!(%err, "QA tick writer stopped");
                        break;
                    }
                }
            })?;
        Ok(Self {
            origin: Instant::now(),
            series: Mutex::default(),
            tx,
        })
    }
}

pub fn install(app: &mut App) {
    if !enabled(
        &Config::from_env(),
        std::env::var("SECTOR0_QA_TICKS").ok().as_deref(),
    ) {
        return;
    }
    match Probe::open() {
        Ok(probe) => {
            app.insert_resource(probe);
            bevy_log::info!("recording QA server ticks in qa-ticks.csv");
        }
        Err(err) => bevy_log::warn!(%err, "QA tick recording disabled"),
    }
}

/// End marker just before returning control to mcrs. The clock measuring
/// work includes this callback, but not the runner's subsequent drain/wait.
/// interval_ns is the monotonic time since the preceding callback, or empty
/// on tick 1. UTC is only for aligning with external captures.
pub fn after_tick(world: &World) {
    let Some(probe) = world.get_resource::<Probe>() else {
        return;
    };
    let Some(pace) = world.get_resource::<TickPace>() else {
        return;
    };
    let Ok(mut series) = probe.series.lock() else {
        return;
    };
    let stamp = Stamp {
        elapsed_ns: u64::try_from(probe.origin.elapsed().as_nanos()).unwrap_or(u64::MAX),
        unix_ns: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_nanos()).ok())
            .unwrap_or_default(),
    };
    if let Some(row) = series.sample(pace, stamp) {
        // Never block a tick on disk I/O. A dropped row leaves a sequence gap.
        let _ = probe.tx.try_send(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcrs_minecraft_engine_world::tick_pace::{TICK_SAMPLES, TickPace};

    #[test]
    fn csv_has_no_fictitious_first_interval_and_ignores_wall_clock_jumps() {
        let mut pace = TickPace::new(20);
        let mut series = Series::default();
        let mut csv = Vec::new();
        for (elapsed_ns, unix_ns) in [(100, 1000), (150, 500), (190, 900)] {
            pace.begin_tick();
            if let Some(row) = series.sample(
                &pace,
                Stamp {
                    elapsed_ns,
                    unix_ns,
                },
            ) {
                row.write_to(&mut csv).unwrap();
            }
            pace.end_tick(42);
        }
        assert_eq!(csv, b"1,1000,100,42,\n2,500,150,42,50\n");
    }

    #[test]
    fn telemetry_requires_both_explicit_opt_in_and_the_isolated_fixture() {
        let local = super::super::Config::new(Some("1"), Some("flat"), Some("false"), None);
        assert!(enabled(&local, Some("1")));
        assert!(!enabled(&super::super::Config::default(), Some("1")));
        for value in [None, Some("0"), Some("true"), Some("x.csv")] {
            assert!(!enabled(&local, value));
        }
    }

    #[test]
    fn reports_completed_tick_once_including_overruns_across_multiple_wraps() {
        let mut pace = TickPace::new(20);
        let mut series = Series::default();
        let mut clock = 0;
        let mut last_work = 0;
        let mut last_gap = None;
        let mut previous = Stamp::default();
        for n in 0..(TICK_SAMPLES * 3 + 2) {
            pace.begin_tick();
            let work = if n == 7 {
                88_000_000
            } else {
                2_500_000 + n as u64
            };
            // Hold the runner for 250 ms between two callbacks without doing extra work.
            let idle = if n == 10 { 250_000_000 } else { 5_000_000 };
            clock += idle + work;
            let stamp = Stamp {
                elapsed_ns: clock,
                unix_ns: 3_000_000_000 + clock,
            };
            let read = series.sample(&pace, stamp);
            if n == 0 {
                assert!(read.is_none());
            } else {
                let row = read.unwrap();
                assert_eq!(row.tick, n as u64);
                assert_eq!(row.stamp, previous);
                assert_eq!(row.work_ns, last_work);
                assert_eq!(row.interval_ns, last_gap);
            }
            last_gap = (n > 0).then_some(idle + work);
            last_work = work;
            previous = stamp;
            pace.end_tick(work);
        }
    }
}

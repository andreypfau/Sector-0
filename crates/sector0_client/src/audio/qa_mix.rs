//! Debug-only recorder of this client's own mix. No desktop or microphone capture.
//! The audio callback never writes a file or waits for the game thread.
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
};

#[derive(Default)]
struct State {
    enabled: AtomicBool,
    rate: AtomicU32,
    missed: AtomicUsize,
    tape: Mutex<Option<Tape>>,
}

struct Tape {
    rate: u32,
    frames: Vec<[f32; 2]>,
    limit: usize,
}

impl State {
    fn start(&self, seconds: u32) -> Result<u32, &'static str> {
        let rate = self.rate.load(Ordering::Acquire);
        if !(8000..=192000).contains(&rate) || !(1..=60).contains(&seconds) {
            return Err("unsupported capture rate or length");
        }
        let mut slot = self.tape.lock().map_err(|_| "recorder unavailable")?;
        if slot.is_some() {
            return Err("already recording");
        }
        let limit = (rate * seconds) as usize;
        let mut frames = Vec::new();
        frames
            .try_reserve_exact(limit)
            .map_err(|_| "cannot reserve audio buffer")?;
        *slot = Some(Tape {
            rate,
            frames,
            limit,
        });
        self.missed.store(0, Ordering::Release);
        self.enabled.store(true, Ordering::Release);
        Ok(rate)
    }

    fn capture(&self, frames: impl ExactSizeIterator<Item = [f32; 2]>) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let Ok(mut slot) = self.tape.try_lock() else {
            self.missed.fetch_add(frames.len(), Ordering::Release);
            return;
        };
        let Some(tape) = slot.as_mut() else { return };
        if frames.len() > tape.limit.saturating_sub(tape.frames.len()) {
            self.missed.fetch_add(frames.len(), Ordering::Release);
            self.enabled.store(false, Ordering::Release);
            return;
        }
        tape.frames.extend(frames);
    }

    fn end(&self) -> Result<Tape, &'static str> {
        self.enabled.store(false, Ordering::Release);
        let tape = self
            .tape
            .lock()
            .map_err(|_| "recorder unavailable")?
            .take()
            .ok_or("not recording")?;
        if self.missed.load(Ordering::Acquire) != 0
            || self.rate.load(Ordering::Acquire) != tape.rate
            || tape.frames.is_empty()
            || !tape.frames.iter().flatten().all(|v| v.is_finite())
        {
            return Err("incomplete or invalid stereo recording");
        }
        Ok(tape)
    }
}

fn destination(root: &std::path::Path, tag: &str) -> Option<PathBuf> {
    ((1..=48).contains(&tag.len())
        && tag
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
    .then(|| root.join(format!("mix-{tag}.f32le")))
}

use bevy::prelude::{App, Resource};
use kira::{Frame, effect::Effect, info::Info};

#[derive(Resource)]
pub(crate) struct Probe {
    state: Arc<State>,
    dir: PathBuf,
}

/// Local QA explicitly opts into a silent mix immediately before the device.
pub fn install(app: &mut App, options: &std::path::Path) {
    if !cfg!(debug_assertions)
        || std::env::var("SECTOR0_QA_LOCAL").as_deref() != Ok("1")
        || std::env::var("SECTOR0_QA_MIX_OUT").as_deref() != Ok("1")
    {
        return;
    }
    if let Some(dir) = options.parent().filter(|p| p.is_absolute() && p.is_dir()) {
        app.insert_resource(Probe {
            state: Arc::default(),
            dir: dir.to_owned(),
        });
    }
}

struct Tap(Arc<State>);

impl Effect for Tap {
    fn init(&mut self, rate: u32, _: usize) {
        self.0.rate.store(rate, Ordering::Release);
    }

    fn on_change_sample_rate(&mut self, rate: u32) {
        self.0.rate.store(rate, Ordering::Release);
        if self.0.enabled.load(Ordering::Acquire) {
            self.0.missed.fetch_add(1, Ordering::Release);
        }
    }

    fn process(&mut self, frames: &mut [Frame], _: f64, _: &Info) {
        self.0.capture(frames.iter().map(|f| [f.left, f.right]));
        // Never play the dedicated test client's mix through the device.
        frames.fill(Frame::ZERO);
    }
}

impl Probe {
    pub(super) fn effect(&self) -> Box<dyn Effect> {
        Box::new(Tap(self.state.clone()))
    }

    pub(crate) fn begin(&self, seconds: u32) -> Result<u32, &'static str> {
        self.state.start(seconds)
    }

    pub(crate) fn discard(&self) {
        // A rate change or an overflow can leave a disabled take awaiting disposal.
        // On disconnect, drop it too so a new session cannot inherit it.
        self.state.enabled.store(false, Ordering::Release);
        if let Ok(mut slot) = self.state.tape.lock() {
            *slot = None;
        }
    }

    pub(crate) fn finish(&self, tag: &str) -> Result<(u32, usize), &'static str> {
        use std::io::Write;
        let path = destination(&self.dir, tag).ok_or("invalid take name")?;
        let tape = self.state.end()?;
        let file = std::fs::File::create_new(path).map_err(|_| "cannot create new stereo take")?;
        let mut writer = std::io::BufWriter::new(file);
        for v in tape.frames.iter().flatten() {
            writer
                .write_all(&v.to_le_bytes())
                .map_err(|_| "cannot write stereo take")?;
        }
        writer.flush().map_err(|_| "cannot flush stereo take")?;
        Ok((tape.rate, tape.frames.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ready() -> Arc<State> {
        let shared = Arc::new(State::default());
        shared.rate.store(48000, Ordering::Release);
        shared
    }

    #[test]
    fn disconnect_discards_an_overflowed_take_before_rejoin() {
        let state = ready();
        let probe = Probe {
            state: state.clone(),
            dir: PathBuf::from("dedicated"),
        };
        probe.begin(1).unwrap();
        state.capture(std::iter::repeat_n([0.1, 0.2], 48001));
        assert!(!state.enabled.load(Ordering::Acquire));
        probe.discard();
        assert_eq!(probe.begin(1), Ok(48000));
        state.capture([[0.1, 0.2]].into_iter());
        probe.discard();
        assert!(state.end().is_err());
    }

    #[test]
    fn tap_preserves_pcm_without_normalizing_or_leaking_between_takes() {
        let s = ready();
        let data = [[0.25, -0.5], [0., 0.], [1.01, -0.8]];
        s.capture(data.into_iter());
        assert_eq!(s.start(1), Ok(48000));
        assert!(s.start(1).is_err());
        s.capture(data.into_iter());
        let tape = s.end().unwrap();
        assert_eq!(tape.frames, data);
        assert!(s.end().is_err());
        s.start(1).unwrap();
        s.capture([[0., 0.]].into_iter());
        assert_eq!(s.end().unwrap().frames, [[0., 0.]]);
    }

    #[test]
    fn overflow_and_missing_chunks_are_errors_not_silent_edits() {
        let s = ready();
        for n in [0, 61, u32::MAX] {
            assert!(s.start(n).is_err());
        }
        s.start(1).unwrap();
        s.capture(std::iter::repeat_n([0.1, 0.2], 48001));
        assert!(s.end().is_err());
        s.start(1).unwrap();
        s.capture([[1., 0.]].into_iter());
        let lock = s.tape.lock().unwrap();
        s.capture([[1., 0.]].into_iter());
        drop(lock);
        assert!(s.end().is_err());
        s.start(1).unwrap();
        s.capture([[1., 0.]].into_iter());
        s.rate.store(44100, Ordering::Release);
        assert!(s.end().is_err());
        s.start(1).unwrap();
        s.capture([[f32::NAN, 0.]].into_iter());
        assert!(s.end().is_err());
    }

    #[test]
    fn only_a_short_plain_take_name_may_be_appended_to_the_local_directory() {
        let dir = PathBuf::from("dedicated");
        assert_eq!(
            destination(&dir, "receive-1"),
            Some(dir.join("mix-receive-1.f32le"))
        );
        for bad in [
            "..",
            "/",
            "a/b",
            r"a\b",
            "F:other",
            "x.wav",
            "",
            &"x".repeat(90),
        ] {
            assert!(destination(&dir, bad).is_none());
        }
    }
}

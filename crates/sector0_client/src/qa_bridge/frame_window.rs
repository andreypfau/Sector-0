//! QA only. Retain the whole benchmark interval, including pauses. Sort once
//! on an explicit report instead of sorting thousands of samples per poll.
use std::collections::VecDeque;

const MAX_SAMPLES: usize = 131_072;

#[derive(Default)]
pub(super) struct Window {
    durations: VecDeque<f64>,
    dropped: usize,
    unfocused: usize,
    offscreen: usize,
}

pub(super) struct Report {
    pub samples: usize,
    pub dropped: usize,
    pub elapsed: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub worst: f64,
    pub slow: usize,
    pub avg_fps: f64,
    pub low: f64,
    pub unfocused: usize,
    pub offscreen: usize,
}

impl Report {
    pub fn foreground(&self) -> bool {
        self.unfocused == 0 && self.offscreen == 0 && self.dropped == 0
    }

    pub fn median_fps(&self) -> f64 {
        1000. / self.p50
    }
}

impl Window {
    #[cfg(test)]
    fn push(&mut self, ms: f64) {
        self.observe(ms, None);
    }

    pub fn observe(&mut self, ms: f64, focus: Option<bool>) {
        if ms.is_finite() && ms > 0. {
            match focus {
                None => self.offscreen = self.offscreen.saturating_add(1),
                Some(false) => self.unfocused = self.unfocused.saturating_add(1),
                Some(true) => {}
            }
            if self.durations.len() == MAX_SAMPLES {
                self.durations.pop_front();
                self.dropped = self.dropped.saturating_add(1);
            }
            self.durations.push_back(ms);
        }
    }

    pub fn clear(&mut self) {
        self.durations.clear();
        self.dropped = 0;
        self.unfocused = 0;
        self.offscreen = 0;
    }

    pub fn report(&self) -> Option<Report> {
        let n = self.durations.len();
        if n == 0 {
            return None;
        }
        let mut v: Vec<_> = self.durations.iter().copied().collect();
        v.sort_unstable_by(f64::total_cmp);
        let percentile = |k: usize| v[(n * k).div_ceil(100) - 1];
        let tail = n.div_ceil(100);
        let elapsed = v.iter().sum::<f64>();
        Some(Report {
            samples: n,
            dropped: self.dropped,
            unfocused: self.unfocused,
            offscreen: self.offscreen,
            elapsed,
            p50: percentile(50),
            p95: percentile(95),
            p99: percentile(99),
            worst: v[n - 1],
            slow: v.iter().filter(|&&ms| ms > 50.).count(),
            avg_fps: n as f64 * 1000. / elapsed,
            low: tail as f64 * 1000. / v[n - tail..].iter().sum::<f64>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_real_focused_window_counts_as_a_foreground_run() {
        let mut run = Window::default();
        for focus in [Some(true), None, Some(false), Some(true)] {
            run.observe(12., focus);
        }
        run.observe(0., Some(false));
        let r = run.report().unwrap();
        assert_eq!((r.samples, r.unfocused, r.offscreen), (4, 1, 1));
        assert!(!r.foreground());
        run.clear();
        run.observe(9., Some(true));
        let r = run.report().unwrap();
        assert!(r.foreground());
        assert_eq!(r.median_fps(), 1000. / 9.);
    }

    #[test]
    fn keeps_long_frames_and_uses_the_entire_run() {
        let mut run = Window::default();
        for v in [f64::NAN, -10., 0., f64::INFINITY] {
            run.push(v);
        }
        assert!(run.report().is_none());
        for v in [720., 80., 50.] {
            run.push(v);
        }
        for _ in 3..1000 {
            run.push(10.);
        }
        let r = run.report().unwrap();
        assert_eq!((r.samples, r.slow, r.worst), (1000, 2, 720.));
        assert_eq!((r.p50, r.p95, r.p99), (10., 10., 10.));
        assert!((r.low - 10000. / 920.).abs() < 0.001);
        assert!((r.elapsed - 10820.).abs() < 0.001);
        assert!((r.avg_fps - 1000000. / r.elapsed).abs() < 0.001);
    }

    #[test]
    fn bounded_buffer_reports_truncation_and_clears_counters() {
        let mut run = Window::default();
        for _ in 0..MAX_SAMPLES {
            run.push(6.);
        }
        run.push(61.);
        let r = run.report().unwrap();
        assert_eq!((r.samples, r.dropped, r.slow), (MAX_SAMPLES, 1, 1));
        run.clear();
        assert!(run.report().is_none());
        for v in 1..=100 {
            run.push(f64::from(v));
        }
        let r = run.report().unwrap();
        assert_eq!((r.p50, r.p95, r.p99, r.dropped), (50., 95., 99., 0));
        assert_eq!(r.low, 10.);
    }
}

use bevy::prelude::*;
use serde::Serialize;

/// Per-pass GPU timing snapshot (EMA milliseconds) exposed to QA metrics.
#[derive(Resource, Clone, Copy, Debug, Default, Serialize)]
pub struct GpuPassTimings {
    pub timestamp_period_ns: f32,
    pub total_frame_ms: f32,
}

/// Converts a pair of raw `wgpu` timestamp query ticks into non-negative milliseconds,
/// safely handling zero period, wraparound (`end < start`), and non-finite inputs.
#[must_use]
pub fn ticks_to_ms(start_ticks: u64, end_ticks: u64, period_ns: f32) -> f32 {
    if !period_ns.is_finite() || period_ns <= 0.0 || end_ticks <= start_ticks {
        return 0.0;
    }
    let delta = (end_ticks - start_ticks) as f64;
    let ms = (delta * f64::from(period_ns)) / 1_000_000.0;
    if ms.is_finite() && (0.0..1000.0).contains(&ms) {
        ms as f32
    } else {
        0.0
    }
}

use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

// Same horizon as qa_bridge::frame_window. The old 2048-value tail
// could hide slow frames at the start of an otherwise valid long run.
const MAX_SAMPLES: usize = 131_072;
type Samples = BTreeMap<&'static str, VecDeque<f32>>;

#[derive(Default, Debug, Clone, Copy, Serialize)]
pub(crate) struct PassLoss {
    busy: usize,
    unsupported: usize,
    invalid: usize,
    evicted: usize,
}
type Losses = BTreeMap<&'static str, PassLoss>;

enum Miss {
    Pending,
    Unsupported,
    Invalid,
}

#[derive(Default)]
struct Window {
    serial: u64,
    enabled: bool,
    detailed: bool,
    rows: Samples,
    losses: Losses,
}

/// Shared by the local QA bridge and render world. A late readback belongs
/// to the window in which its commands were encoded, never to the next run.
#[derive(Resource, Clone, Default)]
pub(crate) struct GpuSamples(Arc<Mutex<Window>>);

impl GpuSamples {
    pub(crate) fn restart(&self, enabled: bool, detailed: bool) {
        if let Ok(mut w) = self.0.lock() {
            w.serial = w.serial.wrapping_add(1);
            w.enabled = enabled;
            w.detailed = enabled && detailed;
            w.rows.clear();
            w.losses.clear();
        }
    }

    fn request(&self, extra: bool) -> Option<Request> {
        let w = self.0.lock().ok()?;
        (w.enabled && (!extra || w.detailed)).then_some(Request {
            epoch: w.serial,
            detailed: w.detailed,
        })
    }

    #[cfg(test)]
    fn epoch(&self) -> Option<u64> {
        let w = self.0.lock().ok()?;
        w.enabled.then_some(w.serial)
    }

    fn missed(&self, serial: u64, pass: &'static str, why: Miss) {
        let Ok(mut w) = self.0.lock() else { return };
        if !w.enabled || w.serial != serial {
            return;
        }
        let counts = w.losses.entry(pass).or_default();
        let value = match why {
            Miss::Pending => &mut counts.busy,
            Miss::Unsupported => &mut counts.unsupported,
            Miss::Invalid => &mut counts.invalid,
        };
        *value = value.saturating_add(1);
    }

    fn record(&self, serial: u64, pass: &'static str, ms: f32) {
        if !(ms.is_finite() && ms > 0.) {
            self.missed(serial, pass, Miss::Invalid);
            return;
        }
        let Ok(mut w) = self.0.lock() else { return };
        if !w.enabled || w.serial != serial {
            return;
        }
        let row = w.rows.entry(pass).or_default();
        let full = row.len() == MAX_SAMPLES;
        if full {
            row.pop_front();
        }
        row.push_back(ms);
        if full {
            let losses = w.losses.entry(pass).or_default();
            losses.evicted = losses.evicted.saturating_add(1);
        }
    }

    pub(crate) fn report(&self) -> (Samples, Losses) {
        self.0
            .lock()
            .map(|w| (w.rows.clone(), w.losses.clone()))
            .unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> Samples {
        self.0.lock().map(|w| w.rows.clone()).unwrap_or_default()
    }
}

struct Readback {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    staging: wgpu::Buffer,
    busy: Arc<AtomicBool>,
}

/// Preserve the original single-buffer baseline by default. Only the
/// dedicated detailed run pipelines three in-flight readbacks per pass.
const DEPTH: usize = 3;

struct Request {
    epoch: u64,
    detailed: bool,
}

impl Request {
    fn available(&self, busy: impl Iterator<Item = bool>) -> Option<usize> {
        busy.take(if self.detailed { DEPTH } else { 1 })
            .position(|b| !b)
    }
}

#[derive(Default)]
pub(super) struct PassClock([Option<Readback>; DEPTH]);

/// Extra probes have no GPU resources outside a detailed recording. Bevy
/// owns one local map per system. Keys are static render pass names.
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct Details<'w, 's> {
    log: Option<Res<'w, GpuSamples>>,
    clocks: Local<'s, BTreeMap<&'static str, PassClock>>,
    queue: Res<'w, bevy::render::renderer::RenderQueue>,
}

pub(super) struct Detail<'a> {
    sample: Sample<'a>,
    period: f32,
}

impl Details<'_, '_> {
    pub(super) fn begin(
        &mut self,
        device: &wgpu::Device,
        label: &'static str,
    ) -> Option<Detail<'_>> {
        let log = self.log.as_deref()?;
        let req = log.request(true)?;
        let sample = self
            .clocks
            .entry(label)
            .or_default()
            .start_for(log, req, device, label)?;
        Some(Detail {
            sample,
            period: self.queue.get_timestamp_period(),
        })
    }
}

impl Detail<'_> {
    pub(super) fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        self.sample.writes()
    }

    pub(super) fn compute_writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        self.sample.compute_writes()
    }

    pub(super) fn finish(self, encoder: &mut wgpu::CommandEncoder) {
        self.sample.finish(encoder, self.period);
    }
}

pub(super) struct Sample<'a> {
    buffers: &'a Readback,
    log: GpuSamples,
    epoch: u64,
    label: &'static str,
}

impl PassClock {
    pub(super) fn start(
        &mut self,
        log: Option<&GpuSamples>,
        device: &wgpu::Device,
        label: &'static str,
    ) -> Option<Sample<'_>> {
        let log = log?;
        self.start_for(log, log.request(false)?, device, label)
    }

    fn start_for(
        &mut self,
        log: &GpuSamples,
        request: Request,
        device: &wgpu::Device,
        label: &'static str,
    ) -> Option<Sample<'_>> {
        let epoch = request.epoch;
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            log.missed(epoch, label, Miss::Unsupported);
            return None;
        }
        let slot = request.available(
            self.0
                .iter()
                .map(|b| b.as_ref().is_some_and(|r| r.busy.load(Ordering::Acquire))),
        );
        let Some(buffer_slot) = slot.and_then(|i| self.0.get_mut(i)) else {
            log.missed(epoch, label, Miss::Pending);
            return None;
        };
        let buffers = buffer_slot.get_or_insert_with(|| {
            let buffer = |usage| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size: 16,
                    usage,
                    mapped_at_creation: false,
                })
            };
            use wgpu::BufferUsages as U;
            Readback {
                queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some(label),
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                }),
                resolved: buffer(U::QUERY_RESOLVE | U::COPY_SRC),
                staging: buffer(U::MAP_READ | U::COPY_DST),
                busy: Arc::default(),
            }
        });
        Some(Sample {
            buffers,
            log: log.clone(),
            epoch,
            label,
        })
    }
}

impl Sample<'_> {
    pub(super) fn writes(&self) -> wgpu::RenderPassTimestampWrites<'_> {
        wgpu::RenderPassTimestampWrites {
            query_set: &self.buffers.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    pub(super) fn compute_writes(&self) -> wgpu::ComputePassTimestampWrites<'_> {
        wgpu::ComputePassTimestampWrites {
            query_set: &self.buffers.queries,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        }
    }

    pub(super) fn finish(self, encoder: &mut wgpu::CommandEncoder, period: f32) {
        let Self {
            buffers,
            log,
            epoch,
            label,
        } = self;
        let busy = buffers.busy.clone();
        busy.store(true, Ordering::Release);
        encoder.resolve_query_set(&buffers.queries, 0..2, &buffers.resolved, 0);
        encoder.copy_buffer_to_buffer(&buffers.resolved, 0, &buffers.staging, 0, 16);
        let staging = buffers.staging.clone();
        encoder.map_buffer_on_submit(&buffers.staging, wgpu::MapMode::Read, .., move |status| {
            if status.is_ok() {
                if let Ok(data) = staging.slice(..).get_mapped_range()
                    && let Ok([start, end]) = bytemuck::try_pod_read_unaligned::<[u64; 2]>(&data)
                {
                    log.record(epoch, label, ticks_to_ms(start, end, period));
                } else {
                    log.missed(epoch, label, Miss::Invalid);
                }
                staging.unmap();
            } else {
                log.missed(epoch, label, Miss::Invalid);
            }
            busy.store(false, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_detailed_measurements_can_reuse_a_free_slot_while_the_first_map_is_pending() {
        let log = GpuSamples::default();
        for (on, extra) in [(false, true), (true, false), (true, true), (true, false)] {
            log.restart(on, extra);
            assert_eq!(log.request(true).is_some(), on && extra);
            assert_eq!(log.request(false).is_some(), on);
            if let Some(req) = log.request(false) {
                for (busy, selected) in [
                    ([false, false, false], Some(0)),
                    ([true, false, false], extra.then_some(1)),
                    ([true, true, false], extra.then_some(2)),
                    ([true, true, true], None),
                    ([false, true, true], Some(0)),
                ] {
                    assert_eq!(req.available(busy.into_iter()), selected);
                }
            }
        }
        log.restart(true, true);
        let epoch = log.request(true).unwrap().epoch;
        log.restart(true, false);
        log.record(epoch, "water", 1.);
        log.missed(epoch, "water", Miss::Pending);
        let (rows, losses) = log.report();
        assert!(rows.is_empty() && losses.is_empty());
    }

    #[test]
    fn reports_loss_and_covers_a_full_minute_above_144_hz() {
        let log = GpuSamples::default();
        log.restart(true, false);
        let epoch = log.epoch().unwrap();
        for _ in 0..18_000 {
            log.record(epoch, "sky", 0.1);
        }
        log.missed(epoch, "sky", Miss::Pending);
        log.missed(epoch, "sky", Miss::Unsupported);
        log.record(epoch, "sky", f32::NAN);
        let (samples, counts) = log.report();
        assert_eq!(samples["sky"].len(), 18_000);
        let row = &counts["sky"];
        assert_eq!(
            (row.busy, row.unsupported, row.invalid, row.evicted),
            (1, 1, 1, 0)
        );
        log.restart(true, false);
        log.missed(epoch, "sky", Miss::Pending);
        assert!(log.report().1.is_empty());
    }

    #[test]
    fn late_maps_cannot_pollute_a_new_window_and_samples_are_bounded() {
        let log = GpuSamples::default();
        assert_eq!(log.epoch(), None);
        log.restart(true, false);
        let first = log.epoch().unwrap();
        log.record(first, "detail", 0.5);
        log.restart(true, false);
        let current = log.epoch().unwrap();
        log.record(first, "detail", 9.);
        log.record(current, "bad", f32::NAN);
        log.record(current, "bad", 0.);
        for i in 0..=MAX_SAMPLES {
            log.record(current, "tint", 1. + i as f32 * 0.001);
        }
        let rows = log.snapshot();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows["tint"].len(), MAX_SAMPLES);
        assert!(rows["tint"][0] > 1.);
        assert_eq!(log.report().1["tint"].evicted, 1);
        log.restart(false, false);
        log.record(current, "detail", 1.);
        assert!(log.snapshot().is_empty());
    }

    #[test]
    fn test_ticks_to_ms_handles_normal_wraparound_and_bad_period() {
        // 1_000_000 ticks at 1.0 ns/tick = 1.0 ms
        assert!((ticks_to_ms(100, 1_000_100, 1.0) - 1.0).abs() < 1e-4);
        // Wraparound / inverted ticks -> 0.0
        assert_eq!(ticks_to_ms(500, 100, 1.0), 0.0);
        // Invalid period -> 0.0
        assert_eq!(ticks_to_ms(0, 1000, f32::NAN), 0.0);
        assert_eq!(ticks_to_ms(0, 1000, -1.0), 0.0);
    }
}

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

const MAX_SAMPLES: usize = 2048;
type Samples = BTreeMap<&'static str, VecDeque<f32>>;

#[derive(Default)]
struct Window {
    serial: u64,
    enabled: bool,
    rows: Samples,
}

/// Shared by the local QA bridge and render world. A late readback belongs
/// to the window in which its commands were encoded, never to the next run.
#[derive(Resource, Clone, Default)]
pub(crate) struct GpuSamples(Arc<Mutex<Window>>);

impl GpuSamples {
    pub(crate) fn restart(&self, enabled: bool) {
        if let Ok(mut w) = self.0.lock() {
            w.serial = w.serial.wrapping_add(1);
            w.enabled = enabled;
            w.rows.clear();
        }
    }

    fn epoch(&self) -> Option<u64> {
        let w = self.0.lock().ok()?;
        w.enabled.then_some(w.serial)
    }

    fn record(&self, serial: u64, pass: &'static str, ms: f32) {
        if !(ms.is_finite() && ms > 0.) {
            return;
        }
        let Ok(mut w) = self.0.lock() else { return };
        if !w.enabled || w.serial != serial {
            return;
        }
        let row = w.rows.entry(pass).or_default();
        if row.len() == MAX_SAMPLES {
            row.pop_front();
        }
        row.push_back(ms);
    }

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

/// At most one asynchronous readback per pass. Skip frames while the GPU
/// is busy. No device polling, waits or allocations on ordinary clients.
#[derive(Default)]
pub(super) struct PassClock(Option<Readback>);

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
        let epoch = log.epoch()?;
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffers = self.0.get_or_insert_with(|| {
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
        if buffers.busy.load(Ordering::Acquire) {
            return None;
        }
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
                }
                staging.unmap();
            }
            busy.store(false, Ordering::Release);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_maps_cannot_pollute_a_new_window_and_samples_are_bounded() {
        let log = GpuSamples::default();
        assert_eq!(log.epoch(), None);
        log.restart(true);
        let first = log.epoch().unwrap();
        log.record(first, "detail", 0.5);
        log.restart(true);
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
        log.restart(false);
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

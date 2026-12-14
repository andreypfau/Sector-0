//! Optional, nearby-only server footprints. Players cannot submit positions.
use super::environment::subscribe;
use super::{ProtocolError, Reader, Writer};
use crate::{
    Footprint, TrailDelta,
    limits::{MAX_FOOTPRINTS, MAX_TRAIL_BYTES},
};
use std::collections::HashSet;

pub const LIFETIME: u32 = 1800; // units of 25 ms at the normal fade speed
pub const MAX_ID: u32 = 8_000_000; // exactly representable even in a signed f32 decal seed

fn valid(d: &TrailDelta) -> Result<(), ProtocolError> {
    if d.add.len() > MAX_FOOTPRINTS
        || d.remove.len() > MAX_FOOTPRINTS
        || (d.reset && !d.remove.is_empty())
    {
        return Err(ProtocolError::OutOfRange {
            field: "trail_count",
        });
    }
    let mut ids = HashSet::with_capacity(d.add.len() + d.remove.len());
    for id in d.add.iter().map(|f| f.id).chain(d.remove.iter().copied()) {
        if !(1..=MAX_ID).contains(&id) || !ids.insert(id) {
            return Err(ProtocolError::OutOfRange { field: "trail_id" });
        }
    }
    for f in &d.add {
        let [_, y, _] = f.pos;
        let h = y - f64::from(f.ground_y);
        if d.clock.wrapping_sub(f.born) >= LIFETIME
            || !(h > 0. && h <= 1.5)
            || f.pos
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 32_000_000.)
            || !f.yaw.is_finite()
            || f.yaw.abs() > std::f32::consts::PI
        {
            return Err(ProtocolError::OutOfRange { field: "footprint" });
        }
    }
    Ok(())
}

pub fn encode(d: &TrailDelta) -> Result<Vec<u8>, ProtocolError> {
    valid(d)?;
    let mut w = Writer::new(MAX_TRAIL_BYTES);
    w.buf.extend_from_slice(&subscribe(d.generation)?);
    w.write_u32(d.sequence);
    w.write_u32(d.clock);
    w.write_bool(d.reset);
    w.write_slice("footprints", &d.add, MAX_FOOTPRINTS, |w, f| {
        w.write_u32(f.id);
        w.write_vec3_f64("position", f.pos)?;
        w.write_f32("yaw", f.yaw)?;
        w.write_i32(f.ground_y);
        w.write_u8(u8::from(f.right) | (u8::from(f.partial) << 1));
        w.write_u32(f.born);
        Ok(())
    })?;
    w.write_slice("removed", &d.remove, MAX_FOOTPRINTS, |w, &id| {
        w.write_u32(id);
        Ok(())
    })?;
    w.finish()
}

pub fn decode(bytes: &[u8]) -> Result<TrailDelta, ProtocolError> {
    let mut r = Reader::new(bytes, MAX_TRAIL_BYTES)?;
    let generation = super::environment::read_generation(&mut r)?;
    let sequence = r.read_u32()?;
    let clock = r.read_u32()?;
    let reset = r.read_bool("reset")?;
    let add = r.read_vec("footprints", MAX_FOOTPRINTS, |r| {
        let id = r.read_u32()?;
        let pos = r.read_vec3_f64("position")?;
        let yaw = r.read_f32("yaw")?;
        let ground_y = r.read_i32()?;
        let kind = r.read_u8()?;
        if kind > 3 {
            return Err(ProtocolError::InvalidTag {
                field: "foot",
                value: kind,
            });
        }
        Ok(Footprint {
            id,
            pos,
            yaw,
            ground_y,
            right: kind & 1 != 0,
            partial: kind & 2 != 0,
            born: r.read_u32()?,
        })
    })?;
    let remove = r.read_vec("removed", MAX_FOOTPRINTS, |r| r.read_u32())?;
    r.finish()?;
    let frame = TrailDelta {
        generation,
        sequence,
        clock,
        reset,
        add,
        remove,
    };
    valid(&frame)?;
    Ok(frame)
}

//! Snapshot side channel. Old peers continue to use only 0x08 on sector0:v1.
use super::{ProtocolError, Reader, Writer};
use crate::limits::{DENSITY_CELLS, MAX_ENVIRONMENT_BYTES, MAX_ENVIRONMENT_CLOUDS};
use crate::{EnvironmentCloud, EnvironmentSnapshot, SmokeCloudMsg};

pub const CHANNEL: &str = "sector0:environment_v1";
const VERSION: u8 = 1;

pub fn subscribe(generation: u32) -> Result<[u8; 5], ProtocolError> {
    if generation == 0 {
        return Err(ProtocolError::OutOfRange {
            field: "generation",
        });
    }
    let [a, b, c, d] = generation.to_be_bytes();
    Ok([VERSION, a, b, c, d])
}

pub fn decode_subscription(bytes: &[u8]) -> Result<u32, ProtocolError> {
    let mut r = Reader::new(bytes, 5)?;
    let value = read_generation(&mut r)?;
    r.finish()?;
    Ok(value)
}

pub(super) fn read_generation(r: &mut Reader<'_>) -> Result<u32, ProtocolError> {
    let version = r.read_u8()?;
    if version != VERSION {
        return Err(ProtocolError::UnsupportedVersion {
            expected: VERSION.into(),
            got: version.into(),
        });
    }
    let generation = r.read_u32()?;
    subscribe(generation)?;
    Ok(generation)
}

pub(super) fn write_cloud(w: &mut Writer, m: &SmokeCloudMsg) -> Result<(), ProtocolError> {
    w.write_u32(m.cloud_id);
    w.write_u32(m.vehicle_id);
    w.write_vec3_f64("center", m.center)?;
    w.write_vec3_f32("velocity", m.velocity)?;
    w.write_f32("radius_m", m.radius_m)?;
    w.write_f32("duration_s", m.duration_s)?;
    w.write_bool(m.blocks_thermal);
    Ok(())
}

pub(super) fn read_cloud(r: &mut Reader<'_>) -> Result<SmokeCloudMsg, ProtocolError> {
    Ok(SmokeCloudMsg {
        cloud_id: r.read_u32()?,
        vehicle_id: r.read_u32()?,
        center: r.read_vec3_f64("center")?,
        velocity: r.read_vec3_f32("velocity")?,
        radius_m: r.read_f32("radius_m")?,
        duration_s: r.read_f32("duration_s")?,
        blocks_thermal: r.read_bool("blocks_thermal")?,
    })
}

fn bounded(len: usize) -> Result<(), ProtocolError> {
    if len > MAX_ENVIRONMENT_CLOUDS {
        return Err(ProtocolError::LimitExceeded {
            field: "clouds",
            len,
            max: MAX_ENVIRONMENT_CLOUDS,
        });
    }
    Ok(())
}

fn validate(clouds: &[EnvironmentCloud]) -> Result<(), ProtocolError> {
    bounded(clouds.len())?;
    // At most 48 entries. Check the prefix without allocating a hash table.
    for (n, c) in clouds.iter().enumerate() {
        let m = &c.event;
        if clouds
            .iter()
            .take(n)
            .any(|p| p.event.cloud_id == m.cloud_id)
        {
            return Err(ProtocolError::OutOfRange {
                field: "duplicate_cloud",
            });
        }
        if !(m.radius_m > 0.
            && m.radius_m <= 64.
            && m.duration_s > f32::from(c.age_ticks) * 0.05
            && m.duration_s <= 300.)
            || m.center.iter().any(|v| v.abs() > 32_000_000.)
            || m.velocity.iter().any(|v| v.abs() > 1024.)
        {
            return Err(ProtocolError::OutOfRange {
                field: "environment_cloud",
            });
        }
    }
    Ok(())
}

pub fn encode(m: &EnvironmentSnapshot) -> Result<Vec<u8>, ProtocolError> {
    validate(&m.clouds)?;
    let mut w = Writer::new(MAX_ENVIRONMENT_BYTES);
    w.buf.extend_from_slice(&subscribe(m.generation)?);
    w.write_u32(m.sequence);
    w.write_u32(m.decor);
    w.write_u8(m.clouds.len() as u8);
    for c in &m.clouds {
        write_cloud(&mut w, &c.event)?;
        w.write_u16(c.age_ticks);
        w.write_bool(c.density.is_some());
        if let Some(grid) = &c.density {
            w.buf.extend_from_slice(grid.as_ref());
        }
    }
    w.finish()
}

pub fn decode(bytes: &[u8]) -> Result<EnvironmentSnapshot, ProtocolError> {
    let mut r = Reader::new(bytes, MAX_ENVIRONMENT_BYTES)?;
    let generation = read_generation(&mut r)?;
    let sequence = r.read_u32()?;
    let decor = r.read_u32()?;
    let count = usize::from(r.read_u8()?);
    bounded(count)?;
    let mut clouds = Vec::with_capacity(count);
    for _ in 0..count {
        let event = read_cloud(&mut r)?;
        let age_ticks = r.read_u16()?;
        let density = if r.read_bool("density_mode")? {
            Some(Box::new(r.read_exact::<DENSITY_CELLS>()?))
        } else {
            None
        };
        clouds.push(EnvironmentCloud {
            event,
            age_ticks,
            density,
        });
    }
    r.finish()?;
    validate(&clouds)?;
    Ok(EnvironmentSnapshot {
        generation,
        sequence,
        decor,
        clouds,
    })
}

use sector0_protocol::{
    Footprint, TrailDelta,
    codec::trails::{decode, encode},
    limits::{MAX_FOOTPRINTS, MAX_TRAIL_BYTES},
};

fn fixture() -> Vec<u8> {
    let s = include_str!("fixtures/trail-v1.hex").trim();
    (0..s.len())
        .step_by(2)
        .map(|p| u8::from_str_radix(&s[p..p + 2], 16).unwrap())
        .collect()
}

#[test]
fn golden_support_side_and_wrapping_age() {
    let frame = fixture();
    let mut m = decode(&frame).unwrap();
    assert_eq!(m.sequence, u32::MAX);
    assert_eq!(
        m.add[0],
        Footprint {
            id: 8,
            pos: [1.5, -60.5, -3.5],
            yaw: 0.5,
            ground_y: -61,
            right: true,
            partial: true,
            born: 100
        }
    );
    assert_eq!(encode(&m).unwrap(), frame);
    m.add[0].born = u32::MAX;
    assert_eq!(decode(&encode(&m).unwrap()).unwrap(), m);
    m.add[0].born = m.clock.wrapping_sub(1800);
    assert!(encode(&m).is_err());
}

#[test]
fn rejects_partial_invalid_age_float_tag_and_conflicting_ids() {
    let frame = fixture();
    for n in 0..frame.len() {
        assert!(decode(&frame[..n]).is_err());
    }
    for (i, b) in [
        (0, 2),
        (4, 0),
        (13, 2),
        (14, 3),
        (19, 0),
        (51, 0),
        (52, 8),
        (56, 111),
    ] {
        let mut bad = frame.clone();
        bad[i] = b;
        assert!(decode(&bad).is_err(), "offset {i}");
    }
    for i in [20, 28, 36, 44] {
        let mut bad = frame.clone();
        bad[i..i + 4].copy_from_slice(&0x7ff8_0000u32.to_be_bytes());
        assert!(decode(&bad).is_err());
    }
    let mut m = decode(&frame).unwrap();
    m.add.push(m.add[0].clone());
    assert!(encode(&m).is_err());
    m.add.pop();
    m.reset = false;
    m.remove.push(8);
    assert!(encode(&m).is_err());
    m.remove = vec![7, 7];
    assert!(encode(&m).is_err());
    m.remove = vec![7];
    assert_eq!(decode(&encode(&m).unwrap()).unwrap(), m);
    m.add[0].yaw = f32::NAN;
    assert!(encode(&m).is_err());
    assert!(decode(&[frame, vec![0]].concat()).is_err());
}

#[test]
fn dense_replacement_is_bounded() {
    let mut m: TrailDelta = decode(&fixture()).unwrap();
    m.reset = false;
    let item = m.add.pop().unwrap();
    for i in 1..=MAX_FOOTPRINTS as u32 {
        m.add.push(Footprint { id: i, ..item });
        m.remove.push(1024 + i);
    }
    let frame = encode(&m).unwrap();
    assert_eq!(frame.len(), MAX_TRAIL_BYTES);
    assert_eq!(decode(&frame).unwrap(), m);
    m.add.push(item);
    assert!(encode(&m).is_err());
}

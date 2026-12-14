use sector0_protocol::{
    EnvironmentCloud, EnvironmentSnapshot, ServerMessage, SmokeCloudMsg,
    codec::environment::{decode, decode_subscription, encode, subscribe},
    limits::{DENSITY_CELLS, MAX_ENVIRONMENT_BYTES, MAX_ENVIRONMENT_CLOUDS},
};

fn fixture() -> Vec<u8> {
    let h = include_str!("fixtures/environment-v1.hex").trim();
    (0..h.len())
        .step_by(2)
        .map(|p| u8::from_str_radix(&h[p..p + 2], 16).unwrap())
        .collect()
}

fn sample() -> EnvironmentSnapshot {
    EnvironmentSnapshot {
        generation: 0x11223344,
        sequence: u32::MAX,
        decor: 0x89abcdef,
        clouds: vec![EnvironmentCloud {
            event: SmokeCloudMsg {
                cloud_id: 2,
                vehicle_id: 7,
                center: [1., -2., 3.5],
                velocity: [0.5, -1., 0.],
                radius_m: 5.,
                duration_s: 10.,
                blocks_thermal: true,
            },
            age_ticks: 32,
            density: None,
        }],
    }
}

#[test]
fn subscription_is_exactly_a_version_and_nonzero_generation() {
    assert_eq!(subscribe(0x11223344).unwrap(), [1, 17, 34, 51, 68]);
    assert!(subscribe(0).is_err());
    assert_eq!(
        decode_subscription(&[1, 17, 34, 51, 68]).unwrap(),
        0x11223344
    );
    for bytes in [
        &[1, 0, 0, 0, 0][..],
        &[0, 0, 0, 0, 1],
        &[1, 1],
        &[1, 0, 0, 0, 1, 1],
    ] {
        assert!(decode_subscription(bytes).is_err());
    }
}

#[test]
fn java_golden_and_existing_legacy_event_agree() {
    let frame = fixture();
    let test = sample();
    assert_eq!(decode(&frame).unwrap(), test);
    assert_eq!(encode(&test).unwrap(), frame);
    let mut legacy = vec![0, 2, 8];
    legacy.extend_from_slice(&frame[14..67]);
    assert_eq!(
        sector0_protocol::encode_server(&ServerMessage::SmokeCloud(test.clouds[0].event.clone()))
            .unwrap(),
        legacy
    );
    assert_eq!(
        sector0_protocol::decode_server(&legacy).unwrap(),
        ServerMessage::SmokeCloud(test.clouds[0].event.clone())
    );
}

#[test]
fn rejects_partial_invalid_repeated_and_oversize_data() {
    let frame = fixture();
    for n in 0..frame.len() {
        assert!(decode(&frame[..n]).is_err());
    }
    for (pos, val) in [(0, 2), (13, 49), (66, 2), (67, 1), (69, 2), (69, 1)] {
        let mut bad = frame.clone();
        bad[pos] = val;
        assert!(decode(&bad).is_err(), "offset {pos}");
    }
    for i in [22, 30, 38, 46, 50, 54, 58, 62] {
        let mut bad = frame.clone();
        bad[i..i + 4].copy_from_slice(&0x7ff8_0000u32.to_be_bytes());
        assert!(decode(&bad).is_err(), "offset {i}");
    }
    let mut bad = frame.clone();
    bad.extend_from_slice(&frame[14..]);
    bad[13] = 2;
    assert!(decode(&bad).is_err());
    assert!(decode(&[frame, vec![0]].concat()).is_err());
    let mut m = sample();
    m.clouds.push(m.clouds[0].clone());
    assert!(encode(&m).is_err());
    m.clouds.pop();
    m.clouds[0].event.radius_m = -1.;
    assert!(encode(&m).is_err());
    m.clouds[0].event.radius_m = 2.;
    m.clouds[0].event.center[1] = f64::NAN;
    assert!(encode(&m).is_err());
}

#[test]
fn bounded_grid_and_empty_clear_roundtrip() {
    let mut m = sample();
    let mut cloud = m.clouds.pop().unwrap();
    assert_eq!(decode(&encode(&m).unwrap()).unwrap(), m);
    cloud.density = Some(Box::new(std::array::from_fn::<_, DENSITY_CELLS, _>(|i| {
        i as u8
    })));
    for id in 0..MAX_ENVIRONMENT_CLOUDS {
        cloud.event.cloud_id = id as u32;
        m.clouds.push(cloud.clone());
    }
    let mut frame = encode(&m).unwrap();
    assert_eq!(frame.len(), MAX_ENVIRONMENT_BYTES);
    assert_eq!(decode(&frame).unwrap(), m);
    frame.push(0);
    assert!(decode(&frame).is_err());
    m.clouds.push(cloud);
    assert!(encode(&m).is_err());
}

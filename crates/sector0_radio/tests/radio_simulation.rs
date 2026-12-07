use glam::DVec3;
use sector0_radio::adpcm::{ImaAdpcmState, decode_frame_640, encode_frame_640};
use sector0_radio::jamming::{
    JammerEmitter, band_overlap, compute_link_quality, compute_radio_jamming, compute_uav_jamming,
};
use sector0_radio::propagation::{compute_station_signal, compute_voice_signal, detune_response};
use sector0_radio::station::{BeaconGenerator, NonRepeatingShuffler};
use sector0_radio::udp_wire::{
    SOURCE_FLAG_HANDHELD_VOICE, SOURCE_FLAG_PTT_START_EDGE, UdpAudioPacket, decode_udp, encode_udp,
};
use sector0_radio::{
    ADPCM_FRAME_BYTES, AUDIO_FRAME_SAMPLES, EwJamMode, FREQ_MAX_KHZ, FREQ_MIN_KHZ, PlacementMode,
    RadioError, ReceiverKind, STATION_88_KHZ, UDP_AUDIO_HEADER_BYTES, UDP_MAGIC,
    UDP_PROTOCOL_VERSION, UdpPacketKind,
};

fn deterministic_sine_frame(freq_hz: f64, amplitude: f64, frame_offset: usize) -> [i16; 640] {
    let mut out = [0i16; AUDIO_FRAME_SAMPLES];
    for (i, sample) in out.iter_mut().enumerate() {
        let idx = (frame_offset * AUDIO_FRAME_SAMPLES + i) as f64;
        let v = (idx * 2.0 * std::f64::consts::PI * freq_hz / 16_000.0).sin() * amplitude;
        *sample = v.round() as i16;
    }
    out
}

#[test]
fn narrow_vehicle_jammer_drowns_station_88_at_196m_clears_at_435m_and_jams_high_upward() {
    let jammer = JammerEmitter {
        id: 1,
        team_id: 1,
        pos: DVec3::ZERO,
        active: true,
        mode: EwJamMode::RadioNarrow,
        placement: PlacementMode::VehicleMounted,
        center_freq_khz: STATION_88_KHZ,
        half_bw_khz: EwJamMode::RadioNarrow.half_bandwidth_khz(),
    };
    let station_s = compute_station_signal(0);
    let (_, tune_gain) = detune_response(STATION_88_KHZ, STATION_88_KHZ);

    // Horizontal ground radius reduced by 30%: 280m -> 196m effective radius, clears past 2.2 * 196m = 431.2m.
    let j_196 = compute_radio_jamming(
        DVec3::new(196.0, 0.0, 0.0),
        STATION_88_KHZ,
        &[jammer],
        |_, _| 0,
    );
    let (q_196, jam_196) = compute_link_quality(station_s, tune_gain, j_196);
    assert!(
        jam_196 >= 0.80,
        "expected jammer_01 >= 0.80 at 196m, got {jam_196}"
    );
    assert!(
        q_196 <= 0.12,
        "expected signal_q <= 0.12 at 196m, got {q_196}"
    );

    let j_315 = compute_radio_jamming(
        DVec3::new(315.0, 0.0, 0.0),
        STATION_88_KHZ,
        &[jammer],
        |_, _| 0,
    );
    let (q_315, _) = compute_link_quality(station_s, tune_gain, j_315);
    assert!(
        (0.15..=0.40).contains(&q_315),
        "expected signal_q in [0.15, 0.40] at 315m, got {q_315}"
    );

    let j_435 = compute_radio_jamming(
        DVec3::new(435.0, 0.0, 0.0),
        STATION_88_KHZ,
        &[jammer],
        |_, _| 0,
    );
    let (q_435, jam_435) = compute_link_quality(station_s, tune_gain, j_435);
    assert_eq!(jam_435, 0.0, "expected zero jamming horizontally at 435m");
    assert!(
        q_435 > 0.95,
        "expected clear station signal at 435m, got {q_435}"
    );

    // Tall upward dome: 450m straight UP still jams strongly even though 435m horizontally is completely clear!
    let j_up_450 = compute_radio_jamming(
        DVec3::new(0.0, 450.0, 0.0),
        STATION_88_KHZ,
        &[jammer],
        |_, _| 0,
    );
    let (q_up_450, jam_up_450) = compute_link_quality(station_s, tune_gain, j_up_450);
    assert!(
        jam_up_450 >= 0.80 && q_up_450 <= 0.12,
        "expected strong upward jamming at 450m altitude, got jam={jam_up_450} q={q_up_450}"
    );

    // Also verify band_overlap ramp edges
    assert_eq!(band_overlap(88_500, 88_000, 500), 1.0);
    assert!((band_overlap(88_650, 88_000, 500) - 0.5).abs() < 1e-5);
    assert_eq!(band_overlap(88_800, 88_000, 500), 0.0);
}

#[test]
fn radio_jamming_applies_equally_to_friendly_receivers() {
    let mut radio_jammer = JammerEmitter {
        id: 10,
        team_id: 1,
        pos: DVec3::ZERO,
        active: true,
        mode: EwJamMode::RadioWide,
        placement: PlacementMode::GroundDeployed,
        center_freq_khz: 54_000,
        half_bw_khz: EwJamMode::RadioWide.half_bandwidth_khz(),
    };
    let rx_pos = DVec3::new(60.0, 0.0, 0.0);
    let j_team1 = compute_radio_jamming(rx_pos, 50_000, &[radio_jammer], |_, _| 2);
    radio_jammer.team_id = 2;
    let j_team2 = compute_radio_jamming(rx_pos, 50_000, &[radio_jammer], |_, _| 2);
    assert!(j_team1 > 0.0);
    assert_eq!(
        j_team1.to_bits(),
        j_team2.to_bits(),
        "radio jamming must be team-agnostic"
    );

    // UAV-only jammer does not jam radio beyond 6m, only weak bleed inside 6m
    let uav_jammer = JammerEmitter {
        id: 11,
        team_id: 1,
        pos: DVec3::ZERO,
        active: true,
        mode: EwJamMode::UavOnly,
        placement: PlacementMode::VehicleMounted,
        center_freq_khz: 50_000,
        half_bw_khz: 0,
    };
    assert_eq!(
        compute_radio_jamming(DVec3::new(6.0, 0.0, 0.0), 50_000, &[uav_jammer], |_, _| 0),
        0.0
    );
    let bleed_3m =
        compute_radio_jamming(DVec3::new(3.0, 0.0, 0.0), 50_000, &[uav_jammer], |_, _| 0);
    assert!((bleed_3m - 0.125).abs() < 1e-6);

    // UAV jamming applies 0.35x multiplier for friendly UAVs, ignores RadioNarrow/RadioWide,
    // and projects a tall sky-ward dome (120m straight up jams far stronger than 120m horizontally).
    let uav_pos = DVec3::new(35.0, 10.0, 0.0);
    let j_friendly_uav = compute_uav_jamming(uav_pos, 1, &[uav_jammer, radio_jammer], |_, _| 1);
    let j_enemy_uav = compute_uav_jamming(uav_pos, 2, &[uav_jammer, radio_jammer], |_, _| 1);
    assert!(j_enemy_uav > 0.0);
    assert!((j_friendly_uav - 0.35 * j_enemy_uav).abs() < 1e-5);

    let j_uav_up_120 = compute_uav_jamming(DVec3::new(0.0, 120.0, 0.0), 2, &[uav_jammer], |_, _| 0);
    let j_uav_horiz_120 =
        compute_uav_jamming(DVec3::new(120.0, 0.0, 0.0), 2, &[uav_jammer], |_, _| 0);
    assert!(
        j_uav_up_120 > j_uav_horiz_120 * 6.0 && j_uav_up_120 > 3.0,
        "UAV jammer must jam strongly high overhead (120m up={j_uav_up_120}) vs 120m sideways ({j_uav_horiz_120})"
    );
}

#[test]
fn terrain_occlusion_and_faraday_enclosure_attenuate_voice_link() {
    let tx = DVec3::ZERO;
    let rx = DVec3::new(300.0, 0.0, 0.0);

    let s_occ0 = compute_voice_signal(tx, rx, ReceiverKind::OwnHandheld, 1.0, 0);
    let s_occ6 = compute_voice_signal(tx, rx, ReceiverKind::OwnHandheld, 1.0, 6);
    let s_occ16 = compute_voice_signal(tx, rx, ReceiverKind::OwnHandheld, 1.0, 16);
    assert!(s_occ0 > s_occ6 && s_occ6 > s_occ16 && s_occ16 > 0.0);

    let s_enclosed = compute_voice_signal(tx, rx, ReceiverKind::OwnHandheld, 0.55, 0);
    assert!((s_enclosed - 0.55 * s_occ0).abs() < 1e-6);

    let rx_far = DVec3::new(900.0, 0.0, 0.0);
    let s_handheld_far = compute_voice_signal(tx, rx_far, ReceiverKind::OwnHandheld, 1.0, 0);
    let s_cab_far = compute_voice_signal(tx, rx_far, ReceiverKind::VehicleCab, 1.0, 0);
    assert_eq!(s_handheld_far, 0.0, "handheld past 825m should drop to 0");
    assert!(
        s_cab_far > 0.0,
        "vehicle cab 1.55x antenna gain should still receive at 900m"
    );

    assert_eq!(
        compute_voice_signal(DVec3::NAN, rx, ReceiverKind::OwnHandheld, 1.0, 0),
        0.0
    );
    assert_eq!(
        compute_voice_signal(tx, rx, ReceiverKind::OwnHandheld, f32::NAN, 0),
        0.0
    );
}

#[test]
fn detune_curve_locks_within_40khz_and_drops_past_240khz() {
    assert_eq!(detune_response(47_300, 47_300), (0.0, 1.0));
    assert_eq!(detune_response(47_340, 47_300), (0.0, 1.0));
    assert_eq!(detune_response(47_260, 47_300), (0.0, 1.0));

    let (det_135, gain_135) = detune_response(47_435, 47_300);
    assert!((det_135 - 0.475).abs() < 1e-6);
    assert!((gain_135 - (-1.0_f32).exp()).abs() < 1e-5);

    let (det_240, gain_240) = detune_response(47_540, 47_300);
    assert!((det_240 - 1.0).abs() < 1e-6);
    assert!(gain_240 > 0.0 && gain_240 < 0.02);

    assert_eq!(detune_response(47_541, 47_300), (1.0, 0.0));
}

#[test]
fn adpcm_roundtrip_and_rejects_step_index_above_88() {
    let frame0 = deterministic_sine_frame(400.0, 12_000.0, 0);
    let mut enc_state = ImaAdpcmState::default();
    let (encoded0, start_pred0, start_idx0) = encode_frame_640(&frame0, &mut enc_state);
    assert_eq!(start_pred0, 0);
    assert_eq!(start_idx0, 0);

    // Golden 16-byte IMA-ADPCM output vector for 400 Hz @ 16 kHz, amp 12000, init state (0, 0).
    // Task 7 Java ImaAdpcmCodec parity test verifies exact byte equality against this vector.
    const EXPECTED_GOLDEN_16: [u8; 16] = [
        0x70, 0x77, 0x77, 0x77, 0x77, 0x80, 0x88, 0x98, 0x99, 0xA9, 0xBA, 0xBB, 0xAB, 0xAB, 0x9A,
        0x08,
    ];
    println!("GOLDEN_ADPCM_FIRST_16 = {:02X?}", &encoded0[..16]);
    assert_eq!(&encoded0[..16], &EXPECTED_GOLDEN_16);

    let decoded0 = decode_frame_640(&encoded0, start_pred0, start_idx0).expect("valid frame");
    let mut sig_power = 0.0_f64;
    let mut err_power = 0.0_f64;
    for (orig, dec) in frame0.iter().zip(decoded0.iter()) {
        let s = *orig as f64;
        let e = (*orig as f64) - (*dec as f64);
        sig_power += s * s;
        err_power += e * e;
    }
    let snr_db = 10.0 * (sig_power / err_power.max(1.0)).log10();
    assert!(
        snr_db > 20.0,
        "expected IMA-ADPCM SNR > 20 dB, got {snr_db:.2} dB"
    );

    // Second frame carries state across encode and still decodes independently from its header
    let frame1 = deterministic_sine_frame(400.0, 12_000.0, 1);
    let (encoded1, start_pred1, start_idx1) = encode_frame_640(&frame1, &mut enc_state);
    let decoded1 =
        decode_frame_640(&encoded1, start_pred1, start_idx1).expect("independent frame1");
    assert_eq!(decoded1.len(), AUDIO_FRAME_SAMPLES);
    let mut sig1 = 0.0_f64;
    let mut err1 = 0.0_f64;
    for (orig, dec) in frame1.iter().zip(decoded1.iter()) {
        let s = *orig as f64;
        let e = (*orig as f64) - (*dec as f64);
        sig1 += s * s;
        err1 += e * e;
    }
    let snr1_db = 10.0 * (sig1 / err1.max(1.0)).log10();
    assert!(
        snr1_db > 25.0,
        "expected steady-state IMA-ADPCM SNR > 25 dB, got {snr1_db:.2} dB"
    );

    let err = decode_frame_640(&encoded0, 0, 89).expect_err("step_index 89 must be rejected");
    assert_eq!(err, RadioError::InvalidStepIndex(89));
}

#[test]
fn udp_wire_roundtrip_and_rejects_bad_magic_truncated_and_oversized() {
    let keepalive = UdpAudioPacket {
        packet_kind: UdpPacketKind::KeepAlive,
        session_token: 0x0123_4567_89AB_CDEF,
        stream_id: 0,
        seq: 42,
        freq_khz: STATION_88_KHZ,
        signal_q_u8: 0,
        detune_u8: 0,
        jammer_u8: 0,
        source_flags: 0,
        receiver_kind: ReceiverKind::OwnHandheld,
        adpcm_step_index: 0,
        adpcm_predictor: 0,
        receiver_id: 0,
        adpcm_payload: None,
    };
    let ka_bytes = encode_udp(&keepalive).expect("encode keepalive");
    assert_eq!(ka_bytes.len(), UDP_AUDIO_HEADER_BYTES);
    assert_eq!(&ka_bytes[0..2], &UDP_MAGIC);
    assert_eq!(ka_bytes[2], UDP_PROTOCOL_VERSION);
    assert_eq!(decode_udp(&ka_bytes).expect("decode keepalive"), keepalive);

    let mut payload = [0u8; ADPCM_FRAME_BYTES];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(3);
    }
    let voice_pkt = UdpAudioPacket {
        packet_kind: UdpPacketKind::ServerRadioRx,
        session_token: 0xDEAD_BEEF_CAFE_BABE,
        stream_id: 4096,
        seq: 9001,
        freq_khz: 47_300,
        signal_q_u8: 210,
        detune_u8: 12,
        jammer_u8: 45,
        source_flags: SOURCE_FLAG_HANDHELD_VOICE | SOURCE_FLAG_PTT_START_EDGE,
        receiver_kind: ReceiverKind::VehicleCab,
        adpcm_step_index: 33,
        adpcm_predictor: -1234,
        receiver_id: 77,
        adpcm_payload: Some(payload),
    };
    let voice_bytes = encode_udp(&voice_pkt).expect("encode voice packet");
    assert_eq!(
        voice_bytes.len(),
        UDP_AUDIO_HEADER_BYTES + ADPCM_FRAME_BYTES
    );
    assert_eq!(
        decode_udp(&voice_bytes).expect("decode voice packet"),
        voice_pkt
    );

    // Bad magic
    let mut bad_magic = voice_bytes.clone();
    bad_magic[0] = b'X';
    assert!(matches!(
        decode_udp(&bad_magic),
        Err(RadioError::BadMagic(_))
    ));

    // Bad version
    let mut bad_ver = voice_bytes.clone();
    bad_ver[2] = 99;
    assert!(matches!(
        decode_udp(&bad_ver),
        Err(RadioError::UnsupportedVersion(99))
    ));

    // Invalid step index (> 88)
    let mut bad_step = voice_bytes.clone();
    bad_step[29] = 89;
    assert_eq!(decode_udp(&bad_step), Err(RadioError::InvalidStepIndex(89)));

    // Invalid frequency
    let mut bad_freq = voice_bytes.clone();
    bad_freq[20..24].copy_from_slice(&(FREQ_MIN_KHZ - 1).to_be_bytes());
    assert!(matches!(
        decode_udp(&bad_freq),
        Err(RadioError::InvalidFrequency(_))
    ));
    bad_freq[20..24].copy_from_slice(&(FREQ_MAX_KHZ + 1).to_be_bytes());
    assert!(matches!(
        decode_udp(&bad_freq),
        Err(RadioError::InvalidFrequency(_))
    ));

    // Truncated (< header and < full audio payload)
    assert!(matches!(
        decode_udp(&voice_bytes[..10]),
        Err(RadioError::TruncatedPacket { .. })
    ));
    assert!(matches!(
        decode_udp(&voice_bytes[..voice_bytes.len() - 1]),
        Err(RadioError::TruncatedPacket { .. })
    ));

    // Oversized (> MAX_UDP_AUDIO_PACKET = 384)
    let mut oversized = voice_bytes.clone();
    oversized.resize(385, 0);
    assert!(matches!(
        decode_udp(&oversized),
        Err(RadioError::OversizedPacket { len: 385, max: 384 })
    ));

    // Trailing bytes on KeepAlive or audio packet
    let mut ka_trailing = ka_bytes;
    ka_trailing.push(0xAA);
    assert_eq!(decode_udp(&ka_trailing), Err(RadioError::TrailingBytes(1)));
    let mut audio_trailing = voice_bytes;
    audio_trailing.push(0xBB);
    assert_eq!(
        decode_udp(&audio_trailing),
        Err(RadioError::TrailingBytes(1))
    );

    // Frequency helpers and enum TryFrom tags
    assert!(sector0_radio::is_valid_freq_khz(FREQ_MIN_KHZ));
    assert!(sector0_radio::is_valid_freq_khz(FREQ_MAX_KHZ));
    assert!(!sector0_radio::is_valid_freq_khz(FREQ_MIN_KHZ - 1));
    assert_eq!(sector0_radio::clamp_freq_khz(10_000), FREQ_MIN_KHZ);
    assert_eq!(sector0_radio::clamp_freq_khz(200_000), FREQ_MAX_KHZ);
    assert!(matches!(
        ReceiverKind::try_from(9),
        Err(RadioError::InvalidTag { .. })
    ));
    assert!(matches!(
        EwJamMode::try_from(9),
        Err(RadioError::InvalidTag { .. })
    ));
    assert!(matches!(
        PlacementMode::try_from(9),
        Err(RadioError::InvalidTag { .. })
    ));
    assert!(matches!(
        UdpPacketKind::try_from(9),
        Err(RadioError::InvalidTag { .. })
    ));
}

#[test]
fn non_repeating_shuffler_never_repeats_over_10000_draws_and_handles_0_and_1_tracks() {
    let mut empty = NonRepeatingShuffler::new(0, 123);
    assert_eq!(empty.next_index(), None);
    assert_eq!(empty.next_index(), None);

    let mut single = NonRepeatingShuffler::new(1, 0);
    for _ in 0..10 {
        assert_eq!(single.next_index(), Some(0));
    }

    for count in [2usize, 5, 11] {
        let mut shuffler = NonRepeatingShuffler::new(count, 0xCAFE_BABE_0001 + count as u64);
        let mut prev = shuffler.next_index().expect("first track");
        assert!(prev < count);
        for draw in 1..10_000 {
            let next = shuffler.next_index().expect("track index");
            assert!(next < count, "out of bounds track index {next}");
            assert_ne!(
                next, prev,
                "repeat at draw {draw} for track_count={count}: {next}"
            );
            prev = next;
        }
    }

    let mut beacon = BeaconGenerator::new();
    let mut max_abs = 0i32;
    for _ in 0..90 {
        let frame = beacon.next_frame();
        for &s in &frame {
            max_abs = max_abs.max((s as i32).abs());
        }
    }
    assert!(max_abs > 1000 && max_abs <= i16::MAX as i32);
}

use crate::{
    ADPCM_FRAME_BYTES, MAX_UDP_AUDIO_PACKET, RadioError, ReceiverKind, UDP_AUDIO_HEADER_BYTES,
    UDP_MAGIC, UDP_PROTOCOL_VERSION, UdpPacketKind, is_valid_freq_khz,
};

pub const SOURCE_FLAG_HANDHELD_VOICE: u8 = 1 << 0;
pub const SOURCE_FLAG_PTT_START_EDGE: u8 = 1 << 2;
pub const SOURCE_FLAG_PTT_END_EDGE: u8 = 1 << 3;

const MAX_ADPCM_STEP_INDEX: u8 = 88;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdpAudioPacket {
    pub packet_kind: UdpPacketKind,
    pub session_token: u64,
    pub stream_id: u32,
    pub seq: u32,
    pub freq_khz: u32,
    pub signal_q_u8: u8,
    pub detune_u8: u8,
    pub jammer_u8: u8,
    pub source_flags: u8,
    pub receiver_kind: ReceiverKind,
    pub adpcm_step_index: u8,
    pub adpcm_predictor: i16,
    pub receiver_id: u32,
    pub adpcm_payload: Option<[u8; ADPCM_FRAME_BYTES]>,
}

fn validate_packet_fields(pkt: &UdpAudioPacket) -> Result<(), RadioError> {
    if pkt.adpcm_step_index > MAX_ADPCM_STEP_INDEX {
        return Err(RadioError::InvalidStepIndex(pkt.adpcm_step_index));
    }
    let valid_freq = match pkt.packet_kind {
        UdpPacketKind::KeepAlive => pkt.freq_khz == 0 || is_valid_freq_khz(pkt.freq_khz),
        UdpPacketKind::ClientVoiceTx | UdpPacketKind::ServerRadioRx => {
            is_valid_freq_khz(pkt.freq_khz)
        }
    };
    if !valid_freq {
        return Err(RadioError::InvalidFrequency(pkt.freq_khz));
    }
    Ok(())
}

/// Encodes a `UdpAudioPacket` into the big-endian `S0` v1 wire format.
pub fn encode_udp(pkt: &UdpAudioPacket) -> Result<Vec<u8>, RadioError> {
    validate_packet_fields(pkt)?;
    let capacity = match (pkt.packet_kind, pkt.adpcm_payload.as_ref()) {
        (UdpPacketKind::KeepAlive, None) => UDP_AUDIO_HEADER_BYTES,
        (UdpPacketKind::KeepAlive, Some(_)) => return Err(RadioError::UnexpectedPayload),
        (UdpPacketKind::ClientVoiceTx | UdpPacketKind::ServerRadioRx, Some(_)) => {
            UDP_AUDIO_HEADER_BYTES + ADPCM_FRAME_BYTES
        }
        (UdpPacketKind::ClientVoiceTx | UdpPacketKind::ServerRadioRx, None) => {
            return Err(RadioError::MissingPayload);
        }
    };

    let mut out = Vec::with_capacity(capacity);
    out.extend_from_slice(&UDP_MAGIC);
    out.push(UDP_PROTOCOL_VERSION);
    out.push(pkt.packet_kind as u8);
    out.extend_from_slice(&pkt.session_token.to_be_bytes());
    out.extend_from_slice(&pkt.stream_id.to_be_bytes());
    out.extend_from_slice(&pkt.seq.to_be_bytes());
    out.extend_from_slice(&pkt.freq_khz.to_be_bytes());
    out.push(pkt.signal_q_u8);
    out.push(pkt.detune_u8);
    out.push(pkt.jammer_u8);
    out.push(pkt.source_flags);
    out.push(pkt.receiver_kind as u8);
    out.push(pkt.adpcm_step_index);
    out.extend_from_slice(&pkt.adpcm_predictor.to_be_bytes());
    out.extend_from_slice(&pkt.receiver_id.to_be_bytes());
    if let Some(payload) = pkt.adpcm_payload.as_ref() {
        out.extend_from_slice(payload);
    }
    Ok(out)
}

struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    fn read_bytes<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, tail) = self.buf.split_at_checked(N)?;
        self.buf = tail;
        head.try_into().ok()
    }

    fn read_u8(&mut self) -> Option<u8> {
        let (&b, tail) = self.buf.split_first()?;
        self.buf = tail;
        Some(b)
    }

    fn read_u32(&mut self) -> Option<u32> {
        self.read_bytes::<4>().map(u32::from_be_bytes)
    }

    fn read_u64(&mut self) -> Option<u64> {
        self.read_bytes::<8>().map(u64::from_be_bytes)
    }

    fn read_i16(&mut self) -> Option<i16> {
        self.read_bytes::<2>().map(i16::from_be_bytes)
    }
}

/// Decodes and validates a big-endian `S0` v1 UDP datagram.
pub fn decode_udp(bytes: &[u8]) -> Result<UdpAudioPacket, RadioError> {
    if bytes.len() > MAX_UDP_AUDIO_PACKET {
        return Err(RadioError::OversizedPacket {
            len: bytes.len(),
            max: MAX_UDP_AUDIO_PACKET,
        });
    }
    if bytes.len() < UDP_AUDIO_HEADER_BYTES {
        return Err(RadioError::TruncatedPacket {
            len: bytes.len(),
            expected: UDP_AUDIO_HEADER_BYTES,
        });
    }

    let mut r = Reader { buf: bytes };
    let trunc = || RadioError::TruncatedPacket {
        len: bytes.len(),
        expected: UDP_AUDIO_HEADER_BYTES,
    };

    let magic = r.read_bytes::<2>().ok_or_else(trunc)?;
    if magic != UDP_MAGIC {
        return Err(RadioError::BadMagic(magic));
    }
    let version = r.read_u8().ok_or_else(trunc)?;
    if version != UDP_PROTOCOL_VERSION {
        return Err(RadioError::UnsupportedVersion(version));
    }
    let packet_kind = UdpPacketKind::try_from(r.read_u8().ok_or_else(trunc)?)?;
    let session_token = r.read_u64().ok_or_else(trunc)?;
    let stream_id = r.read_u32().ok_or_else(trunc)?;
    let seq = r.read_u32().ok_or_else(trunc)?;
    let freq_khz = r.read_u32().ok_or_else(trunc)?;
    let signal_q_u8 = r.read_u8().ok_or_else(trunc)?;
    let detune_u8 = r.read_u8().ok_or_else(trunc)?;
    let jammer_u8 = r.read_u8().ok_or_else(trunc)?;
    let source_flags = r.read_u8().ok_or_else(trunc)?;
    let receiver_kind = ReceiverKind::try_from(r.read_u8().ok_or_else(trunc)?)?;
    let adpcm_step_index = r.read_u8().ok_or_else(trunc)?;
    let adpcm_predictor = r.read_i16().ok_or_else(trunc)?;
    let receiver_id = r.read_u32().ok_or_else(trunc)?;

    let adpcm_payload = match packet_kind {
        UdpPacketKind::KeepAlive => {
            if !r.buf.is_empty() {
                return Err(RadioError::TrailingBytes(r.buf.len()));
            }
            None
        }
        UdpPacketKind::ClientVoiceTx | UdpPacketKind::ServerRadioRx => {
            let expected = UDP_AUDIO_HEADER_BYTES + ADPCM_FRAME_BYTES;
            if r.buf.len() < ADPCM_FRAME_BYTES {
                return Err(RadioError::TruncatedPacket {
                    len: bytes.len(),
                    expected,
                });
            }
            if r.buf.len() > ADPCM_FRAME_BYTES {
                return Err(RadioError::TrailingBytes(r.buf.len() - ADPCM_FRAME_BYTES));
            }
            let payload: [u8; ADPCM_FRAME_BYTES] =
                r.buf.try_into().map_err(|_| RadioError::TruncatedPacket {
                    len: bytes.len(),
                    expected,
                })?;
            Some(payload)
        }
    };

    let pkt = UdpAudioPacket {
        packet_kind,
        session_token,
        stream_id,
        seq,
        freq_khz,
        signal_q_u8,
        detune_u8,
        jammer_u8,
        source_flags,
        receiver_kind,
        adpcm_step_index,
        adpcm_predictor,
        receiver_id,
        adpcm_payload,
    };
    validate_packet_fields(&pkt)?;
    Ok(pkt)
}

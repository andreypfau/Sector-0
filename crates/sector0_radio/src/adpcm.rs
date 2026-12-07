use crate::{ADPCM_FRAME_BYTES, AUDIO_FRAME_SAMPLES, RadioError};

const MAX_STEP_INDEX: u8 = 88;

const INDEX_TABLE: [i8; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

#[rustfmt::skip]
const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17,
    19, 21, 23, 25, 28, 31, 34, 37, 41, 45,
    50, 55, 60, 66, 73, 80, 88, 97, 107, 118,
    130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
    337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
    2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358,
    5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899,
    15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImaAdpcmState {
    pub predictor: i16,
    pub step_index: u8,
}

fn decode_nibble(nibble: u8, state: &mut ImaAdpcmState) -> i16 {
    let idx = (state.step_index.min(MAX_STEP_INDEX)) as usize;
    let step = STEP_TABLE.get(idx).copied().unwrap_or(32_767);
    let mut vpdiff = step >> 3;
    if (nibble & 4) != 0 {
        vpdiff += step;
    }
    if (nibble & 2) != 0 {
        vpdiff += step >> 1;
    }
    if (nibble & 1) != 0 {
        vpdiff += step >> 2;
    }
    let mut predictor = state.predictor as i32;
    if (nibble & 8) != 0 {
        predictor -= vpdiff;
    } else {
        predictor += vpdiff;
    }
    predictor = predictor.clamp(i16::MIN as i32, i16::MAX as i32);
    let delta = INDEX_TABLE
        .get((nibble & 0x0F) as usize)
        .copied()
        .unwrap_or(0) as i32;
    state.predictor = predictor as i16;
    state.step_index = (idx as i32 + delta).clamp(0, MAX_STEP_INDEX as i32) as u8;
    state.predictor
}

fn encode_sample(sample: i16, state: &mut ImaAdpcmState) -> u8 {
    let idx = (state.step_index.min(MAX_STEP_INDEX)) as usize;
    let mut step = STEP_TABLE.get(idx).copied().unwrap_or(32_767);
    let mut diff = (sample as i32) - (state.predictor as i32);
    let mut nibble = 0u8;
    if diff < 0 {
        nibble = 8;
        diff = -diff;
    }
    if diff >= step {
        nibble |= 4;
        diff -= step;
    }
    step >>= 1;
    if diff >= step {
        nibble |= 2;
        diff -= step;
    }
    step >>= 1;
    if diff >= step {
        nibble |= 1;
    }
    // Reconstruct predictor and step_index via decode_nibble so encoder/decoder stay bit-exact.
    decode_nibble(nibble, state);
    nibble
}

/// Encodes 640 PCM samples into 320 IMA-ADPCM bytes (low nibble = even sample, high nibble = odd)
/// and returns the frame's starting `(predictor, step_index)` so each frame decodes independently.
pub fn encode_frame_640(
    samples: &[i16; AUDIO_FRAME_SAMPLES],
    state: &mut ImaAdpcmState,
) -> ([u8; ADPCM_FRAME_BYTES], i16, u8) {
    state.step_index = state.step_index.min(MAX_STEP_INDEX);
    let start_predictor = state.predictor;
    let start_step_index = state.step_index;
    let mut out = [0u8; ADPCM_FRAME_BYTES];
    let (pairs, _) = samples.as_chunks::<2>();
    for (dst, &[even, odd]) in out.iter_mut().zip(pairs) {
        let lo = encode_sample(even, state);
        let hi = encode_sample(odd, state);
        *dst = (lo & 0x0F) | ((hi & 0x0F) << 4);
    }
    (out, start_predictor, start_step_index)
}

/// Decodes 320 IMA-ADPCM bytes into 640 PCM samples starting from `(predictor, step_index)`.
pub fn decode_frame_640(
    payload: &[u8; ADPCM_FRAME_BYTES],
    predictor: i16,
    step_index: u8,
) -> Result<[i16; AUDIO_FRAME_SAMPLES], RadioError> {
    if step_index > MAX_STEP_INDEX {
        return Err(RadioError::InvalidStepIndex(step_index));
    }
    let mut state = ImaAdpcmState {
        predictor,
        step_index,
    };
    let mut out = [0i16; AUDIO_FRAME_SAMPLES];
    let (pairs, _) = out.as_chunks_mut::<2>();
    for (&byte, [even, odd]) in payload.iter().zip(pairs) {
        *even = decode_nibble(byte & 0x0F, &mut state);
        *odd = decode_nibble((byte >> 4) & 0x0F, &mut state);
    }
    Ok(out)
}

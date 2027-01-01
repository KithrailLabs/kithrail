//! One signed dot lane per prompt row in the locked K formats. Only called
//! by the macOS NEON + dotprod reader. Leave other targets and F16 untouched.
use super::fields;
use crate::quantized::k_quants::{BlockQ4K, BlockQ5K, BlockQ6K, BlockQ8K, GgmlType};
use core::arch::aarch64::*;

// One lane per independent row. Each 16-byte vector holds four consecutive
// signed activation bytes for each of four rows. Pack only the current group.
pub(crate) struct Panel {
    x: [[int8x16_t; 4]; 16],
    sums: [int16x4_t; 8],
    d: float32x4_t,
}
const _: () = assert!(size_of::<Panel>() == 1104);

impl Panel {
    fn pack(rows: [&BlockQ8K; 4]) -> Self {
        let rows = rows.map(fields);
        // SAFETY: NEON on this target. Each load reads a complete local array.
        unsafe {
            let x = std::array::from_fn(|chunk| {
                std::array::from_fn(|quad| {
                    let start = chunk * 16 + quad * 4;
                    let v: [i8; 16] = std::array::from_fn(|i| rows[i / 4].qs[start + i % 4]);
                    vld1q_s8(v.as_ptr())
                })
            });
            let sums = std::array::from_fn(|i| {
                // At worst 32 signed bytes total -4096, which fits in i16.
                let s = rows.map(|r| r.bsums[2 * i] + r.bsums[2 * i + 1]);
                vld1_s16(s.as_ptr())
            });
            let d = vld1q_f32(rows.map(|r| r.d).as_ptr());
            Self { x, sums, d }
        }
    }
}

// Each SDOT broadcasts four weight bytes. The lanes remain independent across
// all 256 elements. No reduction crosses rows or changes the order of F32 terms.
#[inline(always)]
fn dot16(mut acc: int32x4_t, panel: &[int8x16_t; 4], w: int8x16_t) -> int32x4_t {
    // SAFETY: all four lane indices are in range. NEON + dotprod are mandatory.
    unsafe {
        acc = vdotq_laneq_s32::<0>(acc, panel[0], w);
        acc = vdotq_laneq_s32::<1>(acc, panel[1], w);
        acc = vdotq_laneq_s32::<2>(acc, panel[2], w);
        vdotq_laneq_s32::<3>(acc, panel[3], w)
    }
}

// Distinct 6-bit multipliers and offsets for each of eight 32-element groups.
// Upper four entries share their top two bits with lower entries' storage.
#[inline(always)]
fn factors(packed: &[u8; 12], i: usize) -> (i32, i16) {
    if i < 4 {
        ((packed[i] & 63) as i32, (packed[i + 4] & 63) as i16)
    } else {
        let low = packed[i + 4];
        let mul = (low & 15) | ((packed[i - 4] >> 6) << 4);
        let offset = (low >> 4) | ((packed[i] >> 6) << 4);
        (mul as i32, offset as i16)
    }
}

pub(crate) trait FourRows: GgmlType<VecDotType = BlockQ8K> {
    fn accumulate(&self, x: &Panel, sum: float32x4_t) -> float32x4_t;
}

// A pair of independent 16-byte dot chains per 32 weights. A scale of at
// most 63 times 256 products of 31 and -128 still fits a signed 32-bit lane.
#[inline(always)]
fn asymmetric(
    lo: &[u8; 128],
    bit5: Option<&[u8; 32]>,
    scale: &[u8; 12],
    step: f32,
    offset: f32,
    x: &Panel,
    sum: float32x4_t,
) -> float32x4_t {
    // SAFETY: the input has four 32-byte pairs of nibbles and, for Q5_K,
    // one 32-byte plane of high bits. Each vector read spans one full half.
    unsafe {
        let zero = vdupq_n_s32(0);
        let mut value = zero;
        let mut bias = zero;
        for i in 0..8 {
            let (mul, min) = factors(scale, i);
            let weights = |half: usize| {
                let p = vld1q_u8(lo[(i / 2) * 32 + half..].as_ptr());
                let nibble = if i % 2 == 0 {
                    vandq_u8(p, vdupq_n_u8(15))
                } else {
                    vshrq_n_u8::<4>(p)
                };
                let bytes = if let Some(extra) = bit5 {
                    let high = vld1q_u8(extra[half..].as_ptr());
                    let flag = vshlq_u8(high, vdupq_n_s8(4 - i as i8));
                    vorrq_u8(nibble, vandq_u8(flag, vdupq_n_u8(16)))
                } else {
                    nibble
                };
                vreinterpretq_s8_u8(bytes)
            };
            let a = dot16(zero, &x.x[2 * i], weights(0));
            let b = dot16(zero, &x.x[2 * i + 1], weights(16));
            value = vmlaq_n_s32(value, vaddq_s32(a, b), mul);
            bias = vmlal_n_s16(bias, x.sums[i], min);
        }
        let sub = vmulq_f32(vmulq_n_f32(x.d, offset), vcvtq_f32_s32(bias));
        let add = vmulq_f32(vmulq_n_f32(x.d, step), vcvtq_f32_s32(value));
        if bit5.is_some() {
            vaddq_f32(sum, vsubq_f32(add, sub))
        } else {
            vaddq_f32(vsubq_f32(sum, sub), add)
        }
    }
}

impl FourRows for BlockQ4K {
    #[inline(always)]
    fn accumulate(&self, x: &Panel, sum: float32x4_t) -> float32x4_t {
        let block = fields(self);
        asymmetric(
            &block.qs,
            None,
            &block.scales,
            block.d.to_f32(),
            block.dmin.to_f32(),
            x,
            sum,
        )
    }
}
impl FourRows for BlockQ5K {
    #[inline(always)]
    fn accumulate(&self, x: &Panel, sum: float32x4_t) -> float32x4_t {
        let block = fields(self);
        asymmetric(
            &block.qs,
            Some(&block.qh),
            &block.scales,
            block.d.to_f32(),
            block.dmin.to_f32(),
            x,
            sum,
        )
    }
}
impl FourRows for BlockQ6K {
    #[inline(always)]
    fn accumulate(&self, x: &Panel, sum: float32x4_t) -> float32x4_t {
        let block = fields(self);
        // Center the six-bit byte before SDOT. Distributing the integer
        // correction is exact (256 * 32 * 128 * 128 is below i32::MAX).
        // SAFETY: each of two 128-element halves has four 16-byte low
        // vectors and two 16-byte high vectors, reused across bit planes.
        unsafe {
            let zero = vdupq_n_s32(0);
            let mut value = zero;
            for i in 0..16 {
                let base = i / 8;
                let lo = vld1q_u8(block.ql[64 * base + (i % 4) * 16..].as_ptr());
                let hi = vld1q_u8(block.qh[32 * base + (i % 2) * 16..].as_ptr());
                let digits = if i % 8 < 4 {
                    vandq_u8(lo, vdupq_n_u8(15))
                } else {
                    vshrq_n_u8::<4>(lo)
                };
                let shifted = vshlq_u8(hi, vdupq_n_s8(4 - (i & 6) as i8));
                let raw = vorrq_u8(digits, vandq_u8(shifted, vdupq_n_u8(48)));
                let centered = vreinterpretq_s8_u8(vsubq_u8(raw, vdupq_n_u8(32)));
                let dot = dot16(zero, &x.x[i], centered);
                value = vmlaq_n_s32(value, dot, i32::from(block.scales[i]));
            }
            let d = vmulq_n_f32(x.d, block.d.to_f32());
            vaddq_f32(sum, vmulq_f32(d, vcvtq_f32_s32(value)))
        }
    }
}

pub(crate) fn grouped<T: FourRows>(
    (m, k, n): (usize, usize, usize),
    lhs: &[f32],
    rhs: &[T],
    out: &mut [f32],
) -> bool {
    let stride = k / 256;
    // The panel is bounded independently of the number of tokens. Keep
    // small outputs on the original loop to avoid extra packing work.
    if T::BLCK_SIZE != 256
        || m < 4
        || n < 128
        || !(256..=12288).contains(&k)
        || !k.is_multiple_of(256)
        || m.checked_mul(k) != Some(lhs.len())
        || n.checked_mul(stride) != Some(rhs.len())
        || m.checked_mul(n) != Some(out.len())
        || rayon::current_num_threads() != 1
    {
        return false;
    }
    let mut activations = vec![BlockQ8K::zeros(); m * stride];
    for (source, row) in lhs
        .chunks_exact(k)
        .zip(activations.chunks_exact_mut(stride))
    {
        BlockQ8K::from_float(source, row);
    }
    let end = m - m % 4;
    let mut panels = Vec::with_capacity(stride);
    for top in (0..end).step_by(4) {
        panels.clear();
        for i in 0..stride {
            panels.push(Panel::pack(std::array::from_fn(|r| {
                &activations[(top + r) * stride + i]
            })));
        }
        for (col, weights) in rhs.chunks_exact(stride).enumerate() {
            // SAFETY: NEON target. Four initialized lanes written to four slots.
            let mut sum = unsafe { vdupq_n_f32(0.0) };
            for (weight, x) in weights.iter().zip(&panels) {
                sum = weight.accumulate(x, sum);
            }
            let mut values = [0f32; 4];
            unsafe { vst1q_f32(values.as_mut_ptr(), sum) };
            for (row, value) in values.into_iter().enumerate() {
                out[(top + row) * n + col] = value;
            }
        }
    }
    for row in end..m {
        let input = &activations[row * stride..(row + 1) * stride];
        for (col, weights) in rhs.chunks_exact(stride).enumerate() {
            out[row * n + col] = T::vec_dot(k, weights, input);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare<T: FourRows>(m: usize, k: usize, n: usize, fast: bool) {
        // Invalid shapes and two-thread calls leave the output untouched.
        let value = |i: usize| ((i * 107 + 17 * (i / 271)) % 5051) as f32 / 201.0 - 11.;
        let mut weights = vec![T::zeros(); k * n / 256];
        let dense: Vec<_> = (0..k * n).map(value).collect();
        T::from_float(&dense, &mut weights);
        let input: Vec<_> = (0..m * k)
            .map(|i| if i < k { 0. } else { value(i + 197) })
            .collect();
        let mut out = vec![f32::INFINITY; m * n];
        let shape = (m, k, n);
        assert!(!grouped(shape, &input, &weights[1..], &mut out));
        assert!(!grouped(shape, &input[1..], &weights, &mut out));
        assert!(!grouped(shape, &input, &weights, &mut out[1..]));
        assert!(!grouped((m, k + 1, n), &input, &weights, &mut out));
        assert!(!grouped((usize::MAX, k, n), &input, &weights, &mut out));
        assert!(out.iter().all(|x| *x == f32::INFINITY));
        assert_eq!(grouped(shape, &input, &weights, &mut out), fast);
        if fast {
            let mut expected = vec![f32::NAN; m * n];
            crate::quantized::k_quants::matmul(shape, &input, &weights, &mut expected).unwrap();
            for (a, b) in out.iter().zip(expected) {
                assert!(a.is_finite());
                assert_eq!(a.to_bits(), b.to_bits());
            }
        } else {
            assert!(out.iter().all(|x| *x == f32::INFINITY));
        }
    }

    #[test]
    fn scaled_blocks_match_at_full_partial_and_parallel_boundaries() {
        for threads in [1, 2] {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    compare::<BlockQ4K>(3, 512, 128, false);
                    compare::<BlockQ4K>(4, 512, 127, false);
                    compare::<BlockQ4K>(4, 256, 128, threads == 1);
                    compare::<BlockQ5K>(9, 768, 131, threads == 1);
                    compare::<BlockQ6K>(15, 1024, 129, threads == 1);
                });
        }
    }
}

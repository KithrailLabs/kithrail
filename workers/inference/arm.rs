//! Apple Silicon CPU kernels for the pinned Candle GGUF reader.
//! The parent module requires little-endian AArch64, NEON and dotprod.
//! The K formats reduce these integer lanes before applying a scale.
//! Four signed products, and the extra four in the Q8 pair, fit in i32.
use crate::quantized::k_quants::{BlockQ8_0 as Q, GgmlType};
use core::arch::aarch64::*;

#[path = "arm_k.rs"]
pub(super) mod k;

// Production runs inside the pinned Candle crate and reads the typed fields.
#[cfg(not(test))]
#[inline(always)]
fn fields<T>(block: &T) -> &T {
    block
}

// The worker integration tests instead compile these modules outside Candle.
// Read the pinned repr(C) layout without adding a public API to the dependency.
#[cfg(test)]
use fixtures::fields;
#[cfg(test)]
mod fixtures {
    use crate::quantized::k_quants::{BlockQ4K, BlockQ5K, BlockQ6K, BlockQ8_0, BlockQ8K};
    use half::f16;

    pub(super) trait View {
        type Fields;
        fn view(&self) -> &Self::Fields;
    }

    pub(super) fn fields<T: View>(v: &T) -> &T::Fields {
        v.view()
    }

    macro_rules! layout {
        ($original:ty, $copy:ident { $($field:ident : $ty:ty),+ }) => {
            #[repr(C)]
            pub(super) struct $copy { $(pub(super) $field : $ty),+ }
            const _: () = {
                assert!(size_of::<$copy>() == size_of::<$original>());
                assert!(align_of::<$copy>() == align_of::<$original>());
            };
            impl View for $original {
                type Fields = $copy;
                fn view(&self) -> &$copy {
                    // SAFETY: both pinned types are padding-free, have identical
                    // repr(C) fields and allow all bit patterns. Shared borrow only.
                    unsafe { &*core::ptr::from_ref(self).cast::<$copy>() }
                }
            }
        };
    }
    layout!(
        BlockQ8_0,
        Q8 {
            d: f16,
            qs: [i8; 32]
        }
    );
    layout!(
        BlockQ4K,
        Q4K {
            d: f16,
            dmin: f16,
            scales: [u8; 12],
            qs: [u8; 128]
        }
    );
    layout!(
        BlockQ5K,
        Q5K {
            d: f16,
            dmin: f16,
            scales: [u8; 12],
            qh: [u8; 32],
            qs: [u8; 128]
        }
    );
    layout!(
        BlockQ6K,
        Q6K {
            ql: [u8; 128],
            qh: [u8; 64],
            scales: [i8; 16],
            d: f16
        }
    );
    layout!(
        BlockQ8K,
        Q8K {
            d: f32,
            qs: [i8; 256],
            bsums: [i16; 16]
        }
    );
}

#[inline(always)]
pub(crate) fn folded(a: int8x16_t, b: int8x16_t) -> int32x4_t {
    // SAFETY: compilation requires both dotprod and NEON above.
    unsafe { vdotq_s32(vdupq_n_s32(0), a, b) }
}

// Q8_0 scales each lane separately in floating point. Preserve its lane
// assignments exactly. Each lane combines a pair from each eight-byte half.
#[inline(always)]
pub(crate) fn ordered(a: int8x16_t, b: int8x16_t) -> int32x4_t {
    folded(permuted(a), permuted(b))
}

#[inline(always)]
fn permuted(a: int8x16_t) -> int8x16_t {
    const PAIRS: [u8; 16] = [0, 1, 8, 9, 2, 3, 10, 11, 4, 5, 12, 13, 6, 7, 14, 15];
    // SAFETY: NEON is required. The read covers exactly the static pattern.
    unsafe { vqtbl1q_s8(a, vld1q_u8(PAIRS.as_ptr())) }
}

struct Packed {
    left: int8x16_t,
    right: int8x16_t,
    scale: f32,
}

#[inline(always)]
fn pack(block: &Q) -> Packed {
    let block = fields(block);
    let (bytes, scale) = (&block.qs, block.d.to_f32());
    // SAFETY: each unaligned load has exactly sixteen initialized input bytes.
    let (a, b) = unsafe { (vld1q_s8(bytes.as_ptr()), vld1q_s8(bytes[16..].as_ptr())) };
    Packed {
        left: permuted(a),
        right: permuted(b),
        scale,
    }
}

// Reuse each weight across R independent prompt rows. Keep the original
// quantizer, per-block scaling, order within each dot and final reduction.
// No weight is transposed on disk or copied for the lifetime of a model.
pub(super) fn grouped(
    (m, k, n): (usize, usize, usize),
    lhs: &[f32],
    rhs: &[Q],
    out: &mut [f32],
) -> bool {
    const R: usize = 8;
    let stride = k / Q::BLCK_SIZE;
    // Keep the ordinary path for decoding, small inputs and parallel calls.
    // Limit the extra packed panel to 256 blocks per row (96 KiB).
    if m < R
        || n == 0
        || !(256..=8192).contains(&k)
        || !k.is_multiple_of(Q::BLCK_SIZE)
        || m.checked_mul(k) != Some(lhs.len())
        || n.checked_mul(stride) != Some(rhs.len())
        || m.checked_mul(n) != Some(out.len())
        || rayon::current_num_threads() != 1
    {
        return false;
    }
    let mut compressed = vec![Q::zeros(); m * stride];
    for (row, to) in lhs.chunks_exact(k).zip(compressed.chunks_exact_mut(stride)) {
        Q::from_float(row, to);
    }
    let mut panel: Vec<[Packed; R]> = Vec::with_capacity(stride);
    let end = m - m % R;
    for top in (0..end).step_by(R) {
        panel.clear();
        for j in 0..stride {
            panel.push(std::array::from_fn(|r| {
                pack(&compressed[(top + r) * stride + j])
            }));
        }
        for (column, weights) in rhs.chunks_exact(stride).enumerate() {
            // SAFETY: this build is restricted to NEON targets.
            let mut sums = [unsafe { vdupq_n_f32(0.0) }; R];
            for (block, inputs) in weights.iter().zip(&panel) {
                let weight = pack(block);
                for r in 0..R {
                    let x = &inputs[r];
                    let left = folded(weight.left, x.left);
                    // SAFETY: NEON and dotprod are required at compile time.
                    sums[r] = unsafe {
                        let dot = vdotq_s32(left, weight.right, x.right);
                        vmlaq_n_f32(sums[r], vcvtq_f32_s32(dot), weight.scale * x.scale)
                    };
                }
            }
            for r in 0..R {
                // SAFETY: the compile-time guard requires NEON.
                out[(top + r) * n + column] = unsafe { vaddvq_f32(sums[r]) };
            }
        }
    }
    for row in end..m {
        let x = &compressed[row * stride..(row + 1) * stride];
        for (column, weights) in rhs.chunks_exact(stride).enumerate() {
            out[row * n + column] = Q::vec_dot(k, weights, x);
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_integer_sum_and_scaled_lane_order() {
        // Each lane sees all signed i8 pairs, at several distinct alignments.
        for seed in 0..=u16::MAX {
            let a: [i8; 16] = std::array::from_fn(|i| (seed as i8).wrapping_add((37 * i) as i8));
            let b: [i8; 16] =
                std::array::from_fn(|i| ((seed >> 8) as i8).wrapping_sub((23 * i) as i8));
            let mut pairs = [0i32; 4];
            for i in 0..16 {
                pairs[(i % 8) / 2] += i32::from(a[i]) * i32::from(b[i]);
            }
            let mut lanes = [0i32; 4];
            // SAFETY: two complete 16-byte vectors. Output has four i32 lanes.
            unsafe {
                let x = vld1q_s8(a.as_ptr());
                let y = vld1q_s8(b.as_ptr());
                vst1q_s32(lanes.as_mut_ptr(), ordered(x, y));
                assert_eq!(vaddvq_s32(folded(x, y)), pairs.iter().sum::<i32>());
            }
            assert_eq!(lanes, pairs);
        }
    }

    #[test]
    fn verify_fallback_and_prompt_boundaries() {
        for threads in [1, 2] {
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap()
                .install(|| {
                    for (m, k, n) in [
                        (7, 512, 8),
                        (8, 256, 3),
                        (9, 512, 2),
                        (31, 8192, 5),
                        (8, 8224, 8),
                        (8, 224, 5),
                    ] {
                        let input = |i: usize| ((i * 53 % 919) as f32 - 322.0) / 17.0;
                        let x: Vec<_> = (0..m * k).map(input).collect();
                        let mut b = vec![Q::zeros(); n * k / 32];
                        let weights: Vec<_> = (91..91 + n * k).map(input).collect();
                        Q::from_float(&weights, &mut b);
                        let mut actual = vec![f32::NEG_INFINITY; m * n];
                        let mut expected = actual.clone();
                        let dims = (m, k, n);
                        assert!(!grouped(dims, &x, &b[1..], &mut actual));
                        assert!(!grouped(dims, &x[1..], &b, &mut actual));
                        assert!(!grouped(dims, &x, &b, &mut actual[1..]));
                        assert!(!grouped((usize::MAX, k, n), &x, &b, &mut actual));
                        let fast = grouped(dims, &x, &b, &mut actual);
                        assert_eq!(fast, threads == 1 && m >= 8 && (256..=8192).contains(&k));
                        if fast {
                            crate::quantized::k_quants::matmul(dims, &x, &b, &mut expected)
                                .unwrap();
                            for (a, b) in actual.iter().zip(expected) {
                                assert!(a.is_finite());
                                assert_eq!(a.to_bits(), b.to_bits());
                            }
                        } else {
                            assert!(actual.iter().all(|v| *v == f32::NEG_INFINITY));
                        }
                    }
                });
        }
    }
}

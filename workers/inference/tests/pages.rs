//! Exercise the extension against the exact Candle version in this lockfile.
#![cfg(unix)]
pub use candle_core::{CpuStorage, Error, Result, quantized, quantized::gguf_file::TensorInfo};
use candle_core::{Device, Module, Shape, Tensor};
use half::f16;
use memmap2::{Mmap, MmapMut};
use quantized::{GgmlDType, QMatMul, QTensor, QuantizedType, k_quants::BlockQ8_0};
use std::sync::Arc;

#[path = "../pages.rs"]
mod pages;

fn fixture(dtype: GgmlDType) -> Result<(TensorInfo, QTensor, Arc<Mmap>)> {
    let values: Vec<_> = (0..16 * 512)
        .map(|i| ((i * 53 % 281) as f32 - 137.0) / 101.0)
        .collect();
    let dense = Tensor::from_vec(values, (16, 512), &Device::Cpu)?;
    let reference = QTensor::quantize(&dense, dtype)?;
    let info = TensorInfo {
        ggml_dtype: dtype,
        shape: dense.shape().clone(),
        offset: 32,
    };
    let mut scratch = MmapMut::map_anon(64 + reference.storage_size_in_bytes())?;
    scratch[64..].copy_from_slice(&reference.data()?);
    Ok((info, reference, Arc::new(scratch.make_read_only()?)))
}

#[test]
fn mapped_kernels_and_token_bytes_match_the_copying_reader() -> Result<()> {
    let input = Tensor::from_vec(
        (0..1024).map(|i| (i % 37) as f32 / 31.).collect::<Vec<_>>(),
        (2, 512),
        &Device::Cpu,
    )?;
    for dtype in [
        GgmlDType::Q4K,
        GgmlDType::Q5K,
        GgmlDType::Q6K,
        GgmlDType::Q8_0,
    ] {
        let (info, reference, map) = fixture(dtype)?;
        let mapped = pages::mapped(&info, 32, &map)?.unwrap();
        assert_eq!(mapped.data()?.as_ptr(), map[64..].as_ptr());
        drop(map);
        assert_eq!(
            mapped.storage_size_in_bytes(),
            reference.storage_size_in_bytes()
        );
        assert_eq!(mapped.data()?, reference.data()?);
        assert_eq!(
            mapped.dequantize(&Device::Cpu)?.to_vec2::<f32>()?,
            reference.dequantize(&Device::Cpu)?.to_vec2::<f32>()?
        );
        assert_eq!(
            QMatMul::from_qtensor(mapped)?
                .forward(&input)?
                .to_vec2::<f32>()?,
            QMatMul::from_qtensor(reference)?
                .forward(&input)?
                .to_vec2::<f32>()?
        );
    }
    Ok(())
}

#[test]
fn mapped_prompt_rows_and_tail_match_copying_reader() -> Result<()> {
    use quantized::k_quants::GgmlType;
    let (info, _, storage) = fixture(GgmlDType::Q8_0)?;
    let blocks = pages::Blocks::<BlockQ8_0>::read(&info, 32, &storage)?;
    let mut weights = vec![BlockQ8_0::zeros(); 16 * 512 / 32];
    let values: Vec<_> = (0..16 * 512)
        .map(|i| ((i * 53 % 281) as f32 - 137.0) / 101.0)
        .collect();
    weights.from_float(&values);
    let input: Vec<f32> = (0..35 * 512)
        .map(|i| ((19 * i % 79) as f32 - 37.0) / 7.)
        .collect();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    for rows in [1, 7, 8, 9, 16, 17, 35] {
        let x = &input[..rows * 512];
        let mut actual = vec![f32::NAN; rows * 16];
        let mut expected = actual.clone();
        let dims = (rows, 512, 16);
        pool.install(|| -> Result<()> {
            blocks.matmul_t(dims, x, &mut actual)?;
            quantized::k_quants::matmul(dims, x, &weights, &mut expected)
        })?;
        for (a, b) in actual.iter().zip(expected) {
            assert!(a.is_finite());
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
    Ok(())
}

#[test]
fn matrix_updates_are_private_and_half_precision_matches() -> Result<()> {
    use pages::Blocks;
    let (info, _, map) = fixture(GgmlDType::Q8_0)?;
    let mut first = Blocks::<BlockQ8_0>::read(&info, 32, &map)?;
    let other = Blocks::<BlockQ8_0>::read(&info, 32, &map)?;
    assert_eq!(first.as_ptr(), other.as_ptr());
    assert!(first.dequantize(8).is_err());
    let values = vec![0.25f32; 16 * 512];
    first.from_float(&values);
    assert_ne!(first.as_ptr(), other.as_ptr());
    assert_eq!(other.as_ptr(), map[64..].as_ptr());
    use quantized::k_quants::GgmlType;
    let mut reference = vec![BlockQ8_0::zeros(); values.len() / 32];
    reference.from_float(&values);
    let lhs = vec![f16::from_f32(0.5); 2 * 512];
    let mut expected = vec![f16::ZERO; 32];
    let mut actual = expected.clone();
    reference.matmul_t_f16((2, 512, 16), &lhs, &mut expected)?;
    first.matmul_t_f16((2, 512, 16), &lhs, &mut actual)?;
    assert_eq!(actual, expected);
    assert!(actual[0] > f16::ZERO);
    Ok(())
}

#[test]
fn invalid_ranges_and_alignment_fail_before_cast() -> Result<()> {
    let (mut info, _, map) = fixture(GgmlDType::Q4K)?;
    for base in [31, 33, 34, u64::MAX - 32, u64::MAX] {
        assert!(pages::mapped(&info, base, &map).is_err());
    }
    for dims in [(0, 512), (16, 0), (16, 511), (usize::MAX, 512)] {
        info.shape = Shape::from(dims);
        assert!(pages::mapped(&info, 32, &map).is_err());
    }
    info.shape = Shape::from((16, 512));
    info.ggml_dtype = GgmlDType::F32;
    assert!(pages::mapped(&info, 32, &map)?.is_none());
    assert!(pages::load(&info, 32)?.is_none());
    Ok(())
}

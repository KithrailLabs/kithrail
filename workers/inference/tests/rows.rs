#[path = "../lookup.rs"]
mod lookup;

use candle_core::{
    Device, Result, Tensor,
    quantized::{GgmlDType, QTensor},
};
use candle_nn::{Embedding, Module};
use lookup::TokenLookup;
use std::sync::Arc;

fn fixture(dtype: GgmlDType) -> Result<Arc<QTensor>> {
    let values: Vec<_> = (0..19 * 512)
        .map(|i| ((i * 67 % 293) as f32 - 102.0) / 137.0)
        .collect();
    let table = Tensor::from_vec(values, (19, 512), &Device::Cpu)?;
    Ok(Arc::new(QTensor::quantize(&table, dtype)?))
}

#[test]
fn selected_blocks_equal_dense_gguf_embeddings() -> Result<()> {
    for dtype in [
        GgmlDType::Q4K,
        GgmlDType::Q5K,
        GgmlDType::Q6K,
        GgmlDType::Q8_0,
    ] {
        let table = fixture(dtype)?;
        let dense = Embedding::new(table.dequantize(&Device::Cpu)?, 512);
        let lookup = TokenLookup::new(table.clone(), 512, &Device::Cpu)?;
        assert!(matches!(lookup, TokenLookup::Rows { .. }));
        assert_eq!(Arc::strong_count(&table), 2);
        let tokens = Tensor::new(&[[0u32, 18, 3], [18, 11, 1]], &Device::Cpu)?;
        for input in [
            tokens.t()?,
            tokens,
            Tensor::new(&[15u32], &Device::Cpu)?,
            Tensor::new(&[1i64, 3, 18], &Device::Cpu)?,
        ] {
            let expected = dense.forward(&input)?;
            let actual = lookup.forward(&input)?;
            assert_eq!(expected.dims(), actual.dims());
            assert_eq!(
                expected.flatten_all()?.to_vec1::<f32>()?,
                actual.flatten_all()?.to_vec1::<f32>()?
            );
        }
    }
    Ok(())
}

#[test]
fn invalid_ids_and_dimensions_fail_before_slicing() -> Result<()> {
    let weights = fixture(GgmlDType::Q8_0)?;
    assert!(TokenLookup::new(weights.clone(), 511, &Device::Cpu).is_err());
    let lookup = TokenLookup::new(weights, 512, &Device::Cpu)?;
    for id in [-1, 19, 1i64 << 32, i64::MAX] {
        assert!(lookup.forward(&Tensor::new(&[id], &Device::Cpu)?).is_err());
    }
    assert!(
        lookup
            .forward(&Tensor::new(&[1.2f32], &Device::Cpu)?)
            .is_err()
    );
    let empty = Tensor::from_vec(Vec::<u32>::new(), (2, 0), &Device::Cpu)?;
    assert_eq!(lookup.forward(&empty)?.dims(), &[2, 0, 512]);
    Ok(())
}

#[test]
fn other_formats_use_the_original_layer() -> Result<()> {
    let table = fixture(GgmlDType::F32)?;
    assert!(matches!(
        TokenLookup::new(table, 512, &Device::Cpu)?,
        TokenLookup::Dense(_)
    ));
    Ok(())
}

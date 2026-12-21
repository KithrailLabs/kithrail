//! Expand only the requested Qwen3 token embeddings on CPU.
//!
//! A 151,936 by 2,560 dense f32 table costs 1,555,824,640 bytes even
//! when the model needs just one token. GGUF stores complete blocks per
//! row. Let the same Candle kernel decode the selected blocks, in input
//! order, including duplicate tokens and batched or strided inputs.
//! The output projection can share the original immutable quantized table.
use candle_core::{
    DType, Device, Result, Tensor,
    quantized::{GgmlDType, QTensor, ggml_file::qtensor_from_ggml},
};
use candle_nn::{Embedding, Module};
use std::sync::Arc;

pub(super) enum TokenLookup {
    Dense(Embedding),
    Rows {
        weights: Arc<QTensor>,
        size: usize,
        width: usize,
        stride: usize,
    },
}

impl TokenLookup {
    pub(super) fn new(weights: Arc<QTensor>, width: usize, device: &Device) -> Result<Self> {
        let (size, columns) = weights.shape().dims2()?;
        if columns != width || width == 0 || size == 0 {
            candle_core::bail!("invalid token embedding dimensions")
        }
        let dtype = weights.dtype();
        if !device.is_cpu()
            || !weights.device().is_cpu()
            || !matches!(
                dtype,
                GgmlDType::Q4K | GgmlDType::Q5K | GgmlDType::Q6K | GgmlDType::Q8_0
            )
        {
            return Ok(Self::Dense(Embedding::new(
                weights.dequantize(device)?,
                width,
            )));
        }
        if !width.is_multiple_of(dtype.block_size()) {
            candle_core::bail!("incomplete quantized row")
        }
        let Some(stride) = (width / dtype.block_size()).checked_mul(dtype.type_size()) else {
            candle_core::bail!("token row size overflow")
        };
        if size.checked_mul(stride) != Some(weights.storage_size_in_bytes()) {
            candle_core::bail!("quantized token table size mismatch")
        }
        Ok(Self::Rows {
            weights,
            size,
            width,
            stride,
        })
    }
}

impl Module for TokenLookup {
    fn forward(&self, tokens: &Tensor) -> Result<Tensor> {
        let (weights, size, width, stride) = match self {
            Self::Dense(e) => return e.forward(tokens),
            Self::Rows {
                weights,
                size,
                width,
                stride,
            } => (weights, *size, *width, *stride),
        };
        if !tokens.device().is_cpu()
            || !matches!(tokens.dtype(), DType::U32 | DType::I64 | DType::U8)
        {
            candle_core::bail!("expected integer token indices on the CPU")
        }
        let mut shape = tokens.dims().to_vec();
        shape.push(width);
        if tokens.elem_count() == 0 {
            return Tensor::zeros(shape, DType::F32, &Device::Cpu);
        }
        let ids = tokens
            .flatten_all()?
            .to_dtype(DType::I64)?
            .to_vec1::<i64>()?;
        let bytes = weights.data()?;
        let mut rows = Vec::with_capacity(ids.len());
        for token in ids {
            if token < 0 || token as u64 >= size as u64 {
                candle_core::bail!("token index outside the embedding table")
            }
            // The checked full-table size above bounds both operations.
            // Slicing at complete blocks preserves the original alignment.
            let start = token as usize * stride;
            let row = qtensor_from_ggml(
                weights.dtype(),
                &bytes[start..start + stride],
                vec![1, width],
                &Device::Cpu,
            )?;
            rows.push(row.dequantize(&Device::Cpu)?);
        }
        if rows.len() == 1 {
            rows[0].reshape(shape)
        } else {
            Tensor::cat(&rows, 0)?.reshape(shape)
        }
    }
}

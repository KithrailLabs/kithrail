//! Build-local Candle extension for a single, verified CPU model per worker.
//! Keep immutable weights as discardable file pages. Unsupported tensors keep
//! the upstream loader. The disk representation stays unchanged.
use super::TensorInfo;
use crate::{
    CpuStorage, Error, Result,
    quantized::{
        GgmlDType, QStorage, QTensor, QuantizedType,
        k_quants::{self, BlockQ4K, BlockQ5K, BlockQ6K, BlockQ8_0, GgmlType},
    },
};
use half::f16;
use memmap2::{Mmap, MmapOptions};
use std::{
    fs::{self, File},
    mem::{align_of, size_of},
    os::unix::fs::MetadataExt,
    sync::{Arc, OnceLock},
};

#[cfg(all(
    target_os = "macos",
    target_arch = "aarch64",
    target_endian = "little",
    target_feature = "neon",
    target_feature = "dotprod"
))]
#[path = "arm.rs"]
pub(crate) mod arm;

type Mapping = std::result::Result<Arc<Mmap>, String>;
static MODEL: OnceLock<Mapping> = OnceLock::new();

fn open_snapshot() -> std::io::Result<Arc<Mmap>> {
    use std::io::{Error, ErrorKind};
    let directory = std::env::current_dir()?;
    let path = directory.join("weights.gguf");
    let mut args = std::env::args_os().skip(1);
    let mut weights = args.next();
    if weights.as_deref() == Some(std::ffi::OsStr::new("--local-format")) {
        let format = directory.join("kithrail-format.json");
        if args.next().as_deref() != Some(format.as_os_str())
            || !fs::symlink_metadata(&format)?.is_file()
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "invalid snapshot formatter",
            ));
        }
        weights = args.next();
    }
    if weights.as_deref() != Some(path.as_os_str())
        || args.next().as_deref() != Some(std::ffi::OsStr::new("--cpu"))
        || fs::symlink_metadata(&directory)?.mode() & 0o777 != 0o700
    {
        return Err(Error::new(
            ErrorKind::InvalidInput,
            "invalid snapshot launch",
        ));
    }
    let expected = fs::symlink_metadata(&path)?;
    let file = File::open(&path)?;
    let actual = file.metadata()?;
    if !expected.is_file()
        || !actual.is_file()
        || expected.ino() != actual.ino()
        || expected.dev() != actual.dev()
        || actual.nlink() != 1
        || actual.mode() & 0o777 != 0o400
        || actual.len() == 0
        || actual.len() > isize::MAX as u64
    {
        return Err(Error::new(ErrorKind::InvalidData, "invalid snapshot file"));
    }
    // SAFETY: The trusted launcher creates a fresh, private read-only clone,
    // verifies it, and never opens it for writing. It unlinks the clone once
    // loading completes. The sandbox does not grant write access. Replacing,
    // truncating or deleting the cached model affects a different inode.
    let pages = unsafe { MmapOptions::new().map_copy_read_only(&file)? };
    Ok(Arc::new(pages))
}

pub(super) fn load(info: &TensorInfo, base: u64) -> Result<Option<QTensor>> {
    if std::env::var_os("KITHRAIL_CPU_SNAPSHOT").as_deref() != Some(std::ffi::OsStr::new("1"))
        || info.shape.dims().len() != 2
    {
        return Ok(None);
    }
    let map = MODEL
        .get_or_init(|| open_snapshot().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(Error::msg)?;
    mapped(info, base, map)
}

pub(super) fn mapped(info: &TensorInfo, base: u64, map: &Arc<Mmap>) -> Result<Option<QTensor>> {
    let blocks: Box<dyn QuantizedType> = match info.ggml_dtype {
        GgmlDType::Q4K => Box::new(Blocks::<BlockQ4K>::read(info, base, map)?),
        GgmlDType::Q5K => Box::new(Blocks::<BlockQ5K>::read(info, base, map)?),
        GgmlDType::Q6K => Box::new(Blocks::<BlockQ6K>::read(info, base, map)?),
        GgmlDType::Q8_0 => Box::new(Blocks::<BlockQ8_0>::read(info, base, map)?),
        _ => return Ok(None),
    };
    QTensor::new(QStorage::Cpu(blocks), info.shape.clone()).map(Some)
}

/// # Safety
/// The pinned type must be a padding-free GGML block with no invalid bit
/// patterns, references, interior mutability or drop glue.
pub(super) unsafe trait DiskBlock: GgmlType + 'static {
    #[cfg(all(
        target_os = "macos",
        target_arch = "aarch64",
        target_endian = "little",
        target_feature = "neon",
        target_feature = "dotprod"
    ))]
    fn prompt(dims: (usize, usize, usize), lhs: &[f32], weights: &[Self], out: &mut [f32]) -> bool;
}

macro_rules! disk_block {
    ($ty:ty, $prompt:path) => {
        // SAFETY: Candle 0.10.2 uses padding-free repr(C) f16, i8 and u8
        // arrays for these types and asserts the sizes at compile time.
        unsafe impl DiskBlock for $ty {
            #[cfg(all(
                target_os = "macos",
                target_arch = "aarch64",
                target_endian = "little",
                target_feature = "neon",
                target_feature = "dotprod"
            ))]
            fn prompt(
                dims: (usize, usize, usize),
                lhs: &[f32],
                weights: &[Self],
                out: &mut [f32],
            ) -> bool {
                $prompt(dims, lhs, weights, out)
            }
        }
    };
}
disk_block!(BlockQ4K, arm::k::grouped);
disk_block!(BlockQ5K, arm::k::grouped);
disk_block!(BlockQ6K, arm::k::grouped);
disk_block!(BlockQ8_0, arm::grouped);

pub(super) struct Blocks<T> {
    map: Arc<Mmap>,
    start: usize,
    count: usize,
    owned: Option<Vec<T>>,
}

impl<T: DiskBlock> Blocks<T> {
    pub(super) fn read(info: &TensorInfo, base: u64, map: &Arc<Mmap>) -> Result<Self> {
        let (rows, width) = info.shape.dims2()?;
        let invalid = || Error::msg("invalid mapped GGUF matrix");
        if info.ggml_dtype != T::DTYPE
            || rows == 0
            || width == 0
            || width % T::BLCK_SIZE != 0
            || info.ggml_dtype.type_size() != size_of::<T>()
        {
            return Err(invalid());
        }
        let count = rows.checked_mul(width).ok_or_else(invalid)? / T::BLCK_SIZE;
        let bytes = count.checked_mul(size_of::<T>()).ok_or_else(invalid)?;
        let start = base
            .checked_add(info.offset)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(invalid)?;
        let end = start.checked_add(bytes).ok_or_else(invalid)?;
        let view = map.get(start..end).ok_or_else(invalid)?;
        if bytes > isize::MAX as usize || view.as_ptr().align_offset(align_of::<T>()) != 0 {
            return Err(invalid());
        }
        Ok(Self {
            map: Arc::clone(map),
            start,
            count,
            owned: None,
        })
    }

    fn blocks(&self) -> &[T] {
        if let Some(owned) = &self.owned {
            return owned;
        }
        // SAFETY: read checked the complete range, alignment and length.
        // DiskBlock permits every pattern and the immutable Arc owns the
        // entire backing mapping for the duration of this borrow.
        unsafe { std::slice::from_raw_parts(self.map[self.start..].as_ptr().cast(), self.count) }
    }

    fn writable(&mut self) -> &mut [T] {
        // Preserve the trait's update semantics without sharing dirty pages.
        if self.owned.is_none() {
            self.owned = Some(self.blocks().to_vec());
        }
        self.owned.as_deref_mut().unwrap()
    }
}

impl<T: DiskBlock> QuantizedType for Blocks<T> {
    fn dtype(&self) -> GgmlDType {
        T::DTYPE
    }
    fn block_size(&self) -> usize {
        T::BLCK_SIZE
    }
    fn size(&self) -> usize {
        self.count * size_of::<T>()
    }
    fn storage_size_in_bytes(&self) -> usize {
        self.size()
    }
    fn as_ptr(&self) -> *const u8 {
        self.blocks().as_ptr().cast()
    }
    fn matmul_t(&self, dims: (usize, usize, usize), lhs: &[f32], out: &mut [f32]) -> Result<()> {
        #[cfg(all(
            target_os = "macos",
            target_arch = "aarch64",
            target_endian = "little",
            target_feature = "neon",
            target_feature = "dotprod"
        ))]
        if T::prompt(dims, lhs, self.blocks(), out) {
            return Ok(());
        }
        k_quants::matmul(dims, lhs, self.blocks(), out)
    }
    fn matmul_t_f16(
        &self,
        dims: (usize, usize, usize),
        lhs: &[f16],
        out: &mut [f16],
    ) -> Result<()> {
        k_quants::matmul_f16(dims, lhs, self.blocks(), out)
    }
    fn dequantize(&self, count: usize) -> Result<CpuStorage> {
        if count != self.count * T::BLCK_SIZE {
            return Err(Error::msg("mismatched GGUF element count"));
        }
        let mut result = vec![0f32; count];
        T::to_float(self.blocks(), &mut result);
        Ok(CpuStorage::F32(result))
    }
    fn from_float(&mut self, values: &[f32]) {
        T::from_float(values, self.writable())
    }
    fn from_float_imatrix(&mut self, values: &[f32], weights: &[f32], width: usize) {
        T::from_float_imatrix(values, self.writable(), weights, width)
    }
}

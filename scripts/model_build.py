"""Prepare pinned, build-local CPU weight readers for mistral.rs and Candle.

The upstream copy in Cargo's registry is never edited. An exact version and
digest are required because this changes internal loader code. Every build,
including a stock CPU comparison, uses the same locked ZIP update.
"""
import hashlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import sys
import tempfile

ENGINE = "mistralrs-core"
VERSION = "0.8.1"
CHECKSUM = "a2b8b9e5c94491d9ceeded3a30291cb6af6ae74810a5776dd55e3bbb8b3429d4"
PACKAGE = ENGINE + "-" + VERSION
CANDLE = "candle-core"
CANDLE_VERSION = "0.10.2"
CANDLE_CHECKSUM = "6bd9895436c1ba5dc1037a19935d084b838db066ff4e15ef7dded020b7c12a4a"
CANDLE_PACKAGE = CANDLE + "-" + CANDLE_VERSION
ZIP = "9.10.0"

# Apply only to the CPU embedding layer for the signed dense Qwen models.
# For tied weights the full output matrix is already exactly the token table.
EDITS = (
    ("use candle_nn::{Embedding, Module};",
     'use candle_nn::Module;\n#[path = "kithrail_lookup.rs"]\nmod kithrail_lookup;\nuse kithrail_lookup::TokenLookup;'),
    ("tok_embeddings: Embedding,", "tok_embeddings: TokenLookup,"),
    ('let qtok_embeddings = ct.tensor("token_embd.weight", device)?;',
     'let qtok_embeddings = Arc::new(ct.tensor("token_embd.weight", device)?);'),
    ("let tok_embeddings = qtok_embeddings.dequantize(device)?;",
     "let tok_embeddings = TokenLookup::new(qtok_embeddings.clone(), embedding_length, device)?;"),
    ('\n            ct.tensor("token_embd.weight", device)?\n', '\n            qtok_embeddings\n'),
    ('\n            ct.tensor("output.weight", device)?\n', '\n            Arc::new(ct.tensor("output.weight", device)?)\n'),
    ("tok_embeddings: Embedding::new(tok_embeddings, embedding_length),", "tok_embeddings,"),
    ("q_weight: Arc::new(output),", "q_weight: output,"),
)


def read_engine(worker, env, offline, engine=ENGINE, version=VERSION, checksum=CHECKSUM):
    package = engine + "-" + version
    key = f'name = "{engine}"\nversion = "{version}"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "{checksum}"'
    lock = (worker / "Cargo.lock").read_text()
    if engine == CANDLE:
        # Cargo represents the build-local patched crate as a path dependency.
        # The source checksum above remains mandatory before extraction.
        key = f'name = "{CANDLE}"\nversion = "{CANDLE_VERSION}"\ndependencies = ['
    if key not in lock:
        raise ValueError("Unexpected inference engine lock. Revalidate the CPU lookup before changing versions.")
    home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    cache = home / "registry/cache"
    pattern = "*/" + package + ".crate"
    if not any(cache.glob(pattern)) and not offline:
        # Fetch a specific public source independently of Cargo's graph.
        # The graph itself requires the prepared local Candle directory.
        with tempfile.TemporaryDirectory(prefix="kithrail-cargo-info-") as scratch:
            subprocess.run(["cargo", "info", "--registry", "crates-io", engine + "@" + version],
                           cwd=scratch, env=env, stdout=subprocess.DEVNULL, check=True)
    for archive in sorted(cache.glob(pattern)):
        data = archive.read_bytes()
        if hashlib.sha256(data).hexdigest() == checksum:
            return data
    raise ValueError(f"Missing or invalid {package}.crate. Populate the locked Cargo cache first.")


def unpack_verified(build, archive, package, checksum):
    if hashlib.sha256(archive).hexdigest() != checksum:
        raise ValueError("Inference engine integrity check failed")
    folder = build / package
    folder.mkdir(mode=0o700)
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as source:
        for entry in source:
            path = Path(entry.name)
            if path.is_absolute() or path.parts[0] != package or ".." in path.parts:
                raise ValueError("Unsafe engine archive path")
            if entry.isdir():
                continue
            if not entry.isreg():
                raise ValueError("Unexpected engine archive member")
            output = build / path
            output.parent.mkdir(parents=True, exist_ok=True)
            with source.extractfile(entry) as binary, output.open("xb") as dest:
                shutil.copyfileobj(binary, dest)
    return folder


def edit_verified(file, edits):
    code = file.read_text()
    for original, updated in edits:
        if code.count(original) != 1:
            raise ValueError(f"The locked {file.name} differs from the supported version")
        code = code.replace(original, updated)
    file.write_text(code)


def install_lookup(worker, build, archive):
    folder = unpack_verified(build, archive, PACKAGE, CHECKSUM)
    models = folder / "src/models"
    for loader in ["quantized_qwen3.rs", "quantized_qwen.rs"]:
        edit_verified(models / loader, EDITS)
    shutil.copyfile(worker / "lookup.rs", models / "kithrail_lookup.rs")
    return folder


APPLE_DOT = 'all(target_os = "macos", target_arch = "aarch64", target_endian = "little", target_feature = "neon", target_feature = "dotprod")'
NEON_CHECKSUM = "2a46cd5cf8f296c3673f61380bac49fd98232472ae5db60dc7babc788fdd0be7"


def install_dots(neon):
    """Only replace the reviewed signed dot products in this exact archive."""
    raw = neon.read_bytes()
    if hashlib.sha256(raw).hexdigest() != NEON_CHECKSUM:
        raise ValueError("locked NEON source differs from the supported version")
    code = raw.decode("utf-8")
    for name, count, function in (
        ("vec_dot_q4k_q8k", 4, "folded"),
        ("vec_dot_q5k_q8k", 4, "folded"),
        ("vec_dot_q6k_q8k", 8, "folded"),
        # Q8_0 accumulates scaled lanes in f32. Preserve their exact order.
        ("vec_dot_q8_0_q8_0", 2, "ordered"),
    ):
        header = "pub(crate) fn " + name + "("
        if code.count(header) != 1:
            raise ValueError("unexpected NEON function")
        start = code.index(header)
        end = code.index("\n}", start)
        region = code[start:end]
        if region.count("vdotq_s32(") != count:
            raise ValueError("unexpected NEON dot product count")
        code = code[:start] + region.replace("vdotq_s32(", function + "(") + code[end:]
    imports = (
        f"#[cfg({APPLE_DOT})]\n"
        "use super::gguf_file::kithrail_pages::arm::{folded, ordered};\n"
        f"#[cfg(not({APPLE_DOT}))]\n"
        "use self::vdotq_s32 as folded;\n"
        f"#[cfg(not({APPLE_DOT}))]\n"
        "use self::vdotq_s32 as ordered;\n"
    )
    neon.write_text(imports + code, encoding="utf-8")


def install_pages(worker, build, archive, *, pages=True):
    folder = unpack_verified(build, archive, CANDLE_PACKAGE, CANDLE_CHECKSUM)
    edit_verified(folder / "Cargo.toml", (
        ('[dependencies.zip]\nversion = "7.2.0"', f'[dependencies.zip]\nversion = "={ZIP}"'),
    ))
    # ZIP 9 validates names on access. Propagate every decoding error. These
    # APIs compile as part of Candle even for a GGUF-only worker.
    edit_verified(folder / "src/npy.rs", tuple(
        (f"let name = {var}.name();",
         f"let name = {var}.name()?;\n                let name = name.as_ref();")
        for var in ("reader", "file")
    ))
    edit_verified(folder / "src/pickle.rs", (
        (".file_names()\n        .map(|f| f.to_string())\n        .collect::<Vec<String>>();",
         ".file_names()\n        .map(|f| f.map(|s| s.into_owned()))\n"
         "        .collect::<std::result::Result<Vec<String>, _>>()?;"),
    ))
    if not pages:
        return folder
    folder_gguf = folder / "src/quantized"
    edit_verified(folder_gguf / "gguf_file.rs", (
        ("use super::{GgmlDType, QTensor};",
         'use super::{GgmlDType, QTensor};\n#[cfg(target_os = "macos")]\n'
         '#[path = "kithrail_pages.rs"]\npub(super) mod kithrail_pages;'),
        ("        let tensor_elems = self.shape.elem_count();",
         """        #[cfg(target_os = "macos")]
        if device.is_cpu() {
            if let Some(weight) = kithrail_pages::load(self, tensor_data_offset)? {
                return Ok(weight);
            }
        }
        let tensor_elems = self.shape.elem_count();"""),
    ))
    shutil.copyfile(worker / "pages.rs", folder_gguf / "kithrail_pages.rs")
    for source in ("arm.rs", "arm_k.rs"):
        shutil.copyfile(worker / source, folder_gguf / source)
    install_dots(folder_gguf / "neon.rs")
    return folder


def lookup_config(worker, build, env=None, offline=False, *, mac=None, stock=False):
    env = os.environ if env is None else env
    config = []
    if not stock:
        loader = install_lookup(worker, build, read_engine(worker, env, offline))
        config += ["--config", "paths=" + json.dumps([str(loader.resolve())])]
    if mac is None:
        mac = sys.platform == "darwin"
    archive = read_engine(worker, env, offline, CANDLE, CANDLE_VERSION, CANDLE_CHECKSUM)
    candle = install_pages(worker, build, archive, pages=mac and not stock)
    # Changing a dependency requires a Cargo patch, not a paths override.
    return config + ["--config", "patch.crates-io.candle-core.path=" + json.dumps(str(candle.resolve()))]


def main():
    """Run a locked worker build or test with the same graph as packaging."""
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stock", action="store_true", help="Disable CPU lookup, mapping and dot product optimizations")
    parser.add_argument("command", choices=["build", "check", "test", "fetch", "tree", "clippy"])
    parser.add_argument("options", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    worker = Path(__file__).resolve().parents[1] / "workers/inference"
    with tempfile.TemporaryDirectory(prefix="kithrail-loader-") as root:
        config = lookup_config(worker, Path(root), offline="--offline" in args.options, stock=args.stock)
        subprocess.run(["cargo", args.command, "--locked", *config, *args.options], cwd=worker, check=True)


if __name__ == "__main__":
    main()

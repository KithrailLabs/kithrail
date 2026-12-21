"""Prepare pinned, build-local CPU weight readers for mistral.rs and Candle.

The upstream copy in Cargo's registry is never edited. An exact version and
digest are required because this changes internal loader code. The dependency
graph, GGUF files, dequantization kernels and Metal/CUDA lookup are unchanged.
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

ENGINE = "mistralrs-core"
VERSION = "0.8.1"
CHECKSUM = "a2b8b9e5c94491d9ceeded3a30291cb6af6ae74810a5776dd55e3bbb8b3429d4"
PACKAGE = ENGINE + "-" + VERSION
CANDLE = "candle-core"
CANDLE_VERSION = "0.10.2"
CANDLE_CHECKSUM = "6bd9895436c1ba5dc1037a19935d084b838db066ff4e15ef7dded020b7c12a4a"
CANDLE_PACKAGE = CANDLE + "-" + CANDLE_VERSION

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
    if key not in (worker / "Cargo.lock").read_text():
        raise ValueError("Unexpected inference engine lock. Revalidate the CPU lookup before changing versions.")
    home = Path(env.get("CARGO_HOME", Path.home() / ".cargo"))
    cache = home / "registry/cache"
    pattern = "*/" + package + ".crate"
    if not any(cache.glob(pattern)) and not offline:
        info = subprocess.check_output(["rustc", "-vV"], cwd=worker, env=env, text=True)
        target = next(line.split(": ",1)[1] for line in info.splitlines() if line.startswith("host: "))
        subprocess.run(["cargo", "fetch", "--locked", "--target", target], cwd=worker, env=env, check=True)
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


def install_pages(worker, build, archive):
    folder = unpack_verified(build, archive, CANDLE_PACKAGE, CANDLE_CHECKSUM)
    folder_gguf = folder / "src/quantized"
    edit_verified(folder_gguf / "gguf_file.rs", (
        ("use super::{GgmlDType, QTensor};",
         'use super::{GgmlDType, QTensor};\n#[cfg(target_os = "macos")]\n'
         '#[path = "kithrail_pages.rs"]\nmod kithrail_pages;'),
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
    return folder


def lookup_config(worker, build, env=None, offline=False, *, mac=None):
    env = os.environ if env is None else env
    folders = [install_lookup(worker, build, read_engine(worker, env, offline))]
    if mac is None:
        mac = sys.platform == "darwin"
    if mac:
        archive = read_engine(worker, env, offline, CANDLE, CANDLE_VERSION, CANDLE_CHECKSUM)
        folders.append(install_pages(worker, build, archive))
    # Paths are local to one Cargo invocation, including offline --locked builds.
    return ["--config", "paths=" + json.dumps([str(f.resolve()) for f in folders])]

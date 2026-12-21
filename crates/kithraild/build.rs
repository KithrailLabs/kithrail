fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Debug builds poll a large CLI/daemon future on the main thread.
        // Reserve 8 MiB of address space. Windows commits pages on demand.
        let flag = match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => "/STACK:8388608",
            Ok("gnu") => "-Wl,--stack,8388608",
            _ => return,
        };
        println!("cargo::rustc-link-arg-bin=kithraild={flag}");
    }
}

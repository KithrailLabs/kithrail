//! Test-only second-stage init for the no-network QEMU smoke test.
//! This executable is never part of a distributed guest or package.
use std::{os::unix::process::CommandExt,process::Command,time::Duration,thread};
fn main() {
    let outcome=Command::new("/bin/sh").arg("/sbin/tool-suite")
        .env_clear().env("PATH","/opt/tools/bin:/usr/local/bin:/usr/bin:/bin")
        .env("HOME","/work/.home").env("TMPDIR","/work/.home/tmp")
        .env("CARGO_NET_OFFLINE","true").env("CARGO_HOME","/work/.home/cargo")
        .env("FONTCONFIG_FILE","/opt/tools/gnu/fonts.conf")
        .env("XDG_RUNTIME_DIR","/work/.home/tmp").env("LANG","C.UTF-8")
        .env("GODOT","/opt/tools/bin/godot")
        .current_dir("/work").gid(1000).uid(1000).status();
    match outcome {
        Ok(exit) if exit.success()=>println!("Kithrail offline game layer passed"),
        other=>println!("Kithrail game test failed {other:?}"),
    }
    loop{thread::sleep(Duration::from_secs(60));}
}

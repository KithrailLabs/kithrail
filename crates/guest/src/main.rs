//! Guest only. Never run a project command on the host.
#[cfg(any(target_os = "linux", test))]
mod capture;
#[cfg(any(target_os = "linux", all(test, unix)))]
mod guard;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(test, target_os = "linux"))]
mod prop;
#[cfg(any(test, target_os = "linux"))]
mod studio_tool;
#[cfg(any(test, target_os = "linux"))]
mod surface;
#[cfg(target_os = "linux")]
fn main() -> anyhow::Result<()> {
    linux::serve()
}
#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("kithrail-guest is an initramfs program for Linux");
    std::process::exit(1)
}

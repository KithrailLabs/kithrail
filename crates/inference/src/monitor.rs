//! Collect conservative scheduling signals. Unknown power or inactivity cannot
//! authorize background inference, including on a laptop with no active GUI.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
#[cfg(any(target_os = "linux", all(test, unix)))]
use std::process::Command;
use std::time::{Duration, Instant};
use sysinfo::{Gpus, System};

#[cfg(any(test, target_os = "linux"))]
mod linux;
mod thermal;

/// Numeric readings only. Cgroup paths may contain account or service names.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct LinuxMemory {
    pub host_total_mib: u64,
    pub host_free_mib: u64,
    pub limit_mib: Option<u64>,
    pub remaining_mib: Option<u64>,
    /// Hundredths of one percent over the last ten seconds.
    pub some_bp: Option<u16>,
    pub full_bp: Option<u16>,
    pub unavailable: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Health {
    pub os: String,
    pub arch: String,
    pub cores: u16,
    pub cpu_pct: u8,
    pub total_mib: u64,
    pub free_mib: u64,
    #[serde(default)]
    pub memory_pressure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux_memory: Option<LinuxMemory>,
    #[serde(default)]
    pub memory_retry_secs: u16,
    #[serde(skip)]
    pub last_memory_warning: Option<(Instant, u16)>,
    pub idle_secs: Option<u64>,
    pub on_ac: Option<bool>,
    pub hot: bool,
    pub temperature: Option<i16>,
    #[serde(default)]
    pub thermal_pending: bool,
    pub gpu: Vec<String>,
    pub gpu_pct: Option<u8>,
    /// At least one enumerated adapter had no valid load sample.
    #[serde(default)]
    pub gpu_incomplete: bool,
    #[serde(skip)]
    pub cpu_pressure: Option<Instant>,
    #[serde(skip)]
    pub gpu_pressure: Option<Instant>,
}
impl Health {
    /// The daemon knows its platform even before a driver responds. A
    /// platform alone cannot authorize work or select a model size.
    pub fn pending() -> Self {
        Self {
            os: std::env::consts::OS.into(),
            arch: std::env::consts::ARCH.into(),
            ..Self::default()
        }
    }

    fn graphics_reading(&mut self, model: &str, load: Option<f32>) {
        self.gpu.push(model.to_owned());
        match load.filter(|v| (0.0..=100.0).contains(v)) {
            Some(pct) => self.gpu_pct = self.gpu_pct.max(Some(pct as u8)),
            None => self.gpu_incomplete = true,
        }
    }
    pub fn complete_gpu_reading(&self) -> bool {
        !self.gpu_incomplete && self.gpu_pct.is_some_and(|usage| usage <= 100)
    }
    /// Stop on the first threshold crossing. Resume only after a continuous
    /// quiet interval so short dips cannot repeatedly reload a large model.
    /// Use monotonic samples, never another device's wall clock.
    pub fn track_pressure(&mut self, previous: &Self, rules: &Contribution, at: Instant) {
        // A model load can consume enough memory to trigger the warning
        // itself. Do not interpret its immediate unload as a safe retry.
        // Increase the delay only when the prior cooldown actually elapsed.
        self.memory_retry_secs = 0;
        self.last_memory_warning = None;
        if rules.enabled {
            let recent = previous
                .last_memory_warning
                .filter(|(when, _)| at.saturating_duration_since(*when) < Duration::from_secs(600));
            self.last_memory_warning = if self.total_mib == 0 && self.free_mib == 0 {
                // A missing sensor sample is neither a recovery nor a
                // fresh warning. Preserve the previous backoff. Time
                // without readings does not complete a quiet interval.
                recent.map(|(when, delay)| {
                    if previous.memory_retry_secs > 0 {
                        (at, delay)
                    } else {
                        (when, delay)
                    }
                })
            } else if self.memory_pressure || self.free_mib < u64::from(rules.min_free_mib) {
                let delay = recent.map_or(15, |(when, seconds)| {
                    if at.saturating_duration_since(when).as_secs() >= u64::from(seconds) {
                        seconds.saturating_mul(2).min(300)
                    } else {
                        seconds
                    }
                });
                Some((at, delay))
            } else {
                recent
            };
            if let Some((when, seconds)) = self.last_memory_warning {
                self.memory_retry_secs = u64::from(seconds)
                    .saturating_sub(at.saturating_duration_since(when).as_secs())
                    as u16;
            }
        }
        let missing = self.total_mib == 0 && self.free_mib == 0;
        let last = |old: Option<Instant>, load: Option<u8>, limit: u8| {
            if !rules.enabled || limit >= 100 {
                return None;
            }
            // Missing system samples cannot prove a quiet interval.
            // Never start a cooldown for an unsupported, idle sensor.
            if old.is_some() && (missing || load.is_none()) {
                return Some(at);
            }
            if load.is_some_and(|n| n >= limit) {
                return Some(at);
            }
            old.filter(|t| at.saturating_duration_since(*t) < Duration::from_secs(15))
        };
        self.cpu_pressure = last(
            previous.cpu_pressure,
            Some(self.cpu_pct),
            rules.max_cpu_percent,
        );
        let load = self
            .gpu_pct
            .filter(|pct| self.complete_gpu_reading() || *pct >= rules.max_gpu_percent);
        self.gpu_pressure = last(previous.gpu_pressure, load, rules.max_gpu_percent);
    }
}

/// Node-wide ceilings across projects and billing accounts. A slot belongs
/// to one active agent for its whole job, including tool and VM work.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderSlots {
    pub codex: u8,
    pub claude: u8,
    pub cursor: u8,
    pub local: u8,
}
impl Default for ProviderSlots {
    fn default() -> Self {
        Self {
            codex: 1,
            claude: 1,
            cursor: 1,
            local: 1,
        }
    }
}
impl ProviderSlots {
    pub fn limit(&self, provider: &str) -> u8 {
        match provider {
            "codex" => self.codex,
            "claude" => self.claude,
            "cursor" => self.cursor,
            "local" => self.local,
            _ => 0,
        }
    }

    /// Zero holds new jobs across all accounts and projects. An existing
    /// job keeps its slot and must still respect its own grant and limits.
    pub fn paused(&self, provider: &str) -> bool {
        self.limit(provider) == 0
    }

    fn check(&self) -> Result<()> {
        ensure!(
            (1..=16).contains(&self.local)
                && [self.codex, self.claude, self.cursor]
                    .iter()
                    .all(|limit| *limit <= 16),
            "allow 1 to 16 local agents and 0 to 16 agents per hosted provider"
        );
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Contribution {
    pub enabled: bool,
    pub idle_seconds: u32,
    pub allow_battery: bool,
    pub headless: bool,
    pub max_cpu_percent: u8,
    pub max_gpu_percent: u8,
    pub max_celsius: u8,
    pub min_free_mib: u32,
    pub slots: u8,
    pub provider_slots: ProviderSlots,
    /// Starts of missing local benchmark suites in a rolling 24-hour window.
    /// This is independent of permission to download or connect models.
    pub idle_benchmarks: u8,
    pub utc_hours: Vec<u8>,
}
impl Default for Contribution {
    fn default() -> Self {
        Self {
            enabled: false,
            idle_seconds: 600,
            allow_battery: false,
            headless: false,
            max_cpu_percent: 85,
            max_gpu_percent: 85,
            max_celsius: 85,
            min_free_mib: 1024,
            slots: 1,
            provider_slots: ProviderSlots::default(),
            idle_benchmarks: 0,
            utc_hours: (0..24).collect(),
        }
    }
}
impl Contribution {
    /// Waiting for a quiet sample after a load stop must not count as a
    /// fresh interruption.
    pub const CPU_LIMIT: &'static str = "CPU limit";
    pub const GPU_LIMIT: &'static str = "GPU limit";

    pub fn check(&self) -> Result<()> {
        self.provider_slots.check()?;
        ensure!(
            (1..=16).contains(&self.slots)
                && self.idle_benchmarks <= 24
                && self.max_cpu_percent <= 100
                && self.max_gpu_percent <= 100
                && self.max_celsius <= 100
                && self.utc_hours.iter().all(|h| *h < 24),
            "invalid node contribution limit"
        );
        if self.headless {
            ensure!(
                cfg!(target_os = "linux"),
                "headless override requires Linux"
            );
        }
        Ok(())
    }
    fn waiting_for_idle(&self, h: &Health) -> bool {
        !self.headless
            && self.idle_seconds > 0
            && h.idle_secs.is_none_or(|n| n < self.idle_seconds as u64)
    }
    /// An automatically scheduled VM still uses the host's CPU and memory
    /// when no model is attached or the provider runs on another computer.
    /// Its idle gate is independent of local accelerator utilization.
    pub fn automatic_guest_blocked(
        &self,
        h: &Health,
        at: u64,
        local: bool,
    ) -> Option<&'static str> {
        self.blocked(h, at, local)
            .or_else(|| self.waiting_for_idle(h).then_some("Waiting for inactivity"))
    }
    /// A read-only status query may finish accounting for work that has
    /// already left this computer. It never dispatches compute or a merge.
    pub fn receipt_blocked(&self, h: &Health, at: u64) -> Option<&'static str> {
        if !self.enabled {
            return Some("Contributions paused");
        }
        if h.total_mib == 0 && h.free_mib == 0 {
            return Some("Waiting for a fresh system reading");
        }
        if !self.utc_hours.contains(&((at / 3600 % 24) as u8)) {
            return Some("Outside contribution hours");
        }
        if !self.allow_battery {
            match h.on_ac {
                None => return Some("Waiting for a power reading"),
                Some(false) => return Some("AC power required"),
                Some(true) => {}
            }
        }
        if h.hot || h.temperature.is_some_and(|t| t >= self.max_celsius as i16) {
            return Some("Thermal pressure");
        }
        if h.thermal_pending {
            return Some("Waiting for a fresh temperature reading");
        }
        if h.memory_pressure || h.free_mib < u64::from(self.min_free_mib) {
            return Some("Memory pressure");
        }
        if h.memory_retry_secs != 0 {
            return Some("Waiting for memory to settle");
        }
        None
    }
    pub fn blocked(&self, h: &Health, at: u64, local: bool) -> Option<&'static str> {
        if let Some(reason) = self.receipt_blocked(h, at) {
            return Some(reason);
        }
        if local && self.waiting_for_idle(h) {
            return Some("Waiting for inactivity");
        }
        if h.cpu_pct >= self.max_cpu_percent && self.max_cpu_percent < 100 {
            return Some(Self::CPU_LIMIT);
        }
        if local
            && self.max_gpu_percent < 100
            && h.gpu_pct.is_some_and(|p| p >= self.max_gpu_percent)
        {
            return Some(Self::GPU_LIMIT);
        }
        if self.max_cpu_percent < 100 && h.cpu_pressure.is_some() {
            return Some("Waiting for CPU load to settle");
        }
        if local && self.max_gpu_percent < 100 && h.gpu_pressure.is_some() {
            return Some("Waiting for GPU load to settle");
        }
        None
    }
}

/// A session service may be starting or unavailable. A blocked system command
/// must not take the whole hardware monitor down with it. Keep this well under
/// the mandatory 700 ms deadline for a complete resource sample.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn sensor_output(program: &str, args: &[&str]) -> Option<String> {
    use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
    use std::{io::Read, process::Stdio};
    let deadline = Instant::now() + Duration::from_millis(250);
    let mut child = Command::new(program)
        .env_clear()
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    // Never wait for an inherited pipe or parse a truncated power reading.
    let stdout = child.stdout.take()?;
    fcntl_setfl(&stdout, fcntl_getfl(&stdout).ok()? | OFlags::NONBLOCK).ok()?;
    let mut output = String::new();
    stdout.take(8193).read_to_string(&mut output).ok()?;
    (output.len() <= 8192).then_some(output)
}

#[cfg(windows)]
pub fn inactivity() -> Option<u64> {
    kithrail_windows::idle_seconds()
}
#[cfg(windows)]
fn power() -> Option<bool> {
    kithrail_windows::ac_power()
}
#[cfg(windows)]
fn hot() -> bool {
    false
} // No thermal sensor. Local dispatch is disabled independently.

#[cfg(target_os = "macos")]
pub fn inactivity() -> Option<u64> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event: u32) -> f64;
    }
    // Combined session, any event type. No event contents are captured.
    let secs = unsafe { CGEventSourceSecondsSinceLastEventType(0, u32::MAX) };
    (secs.is_finite() && (0.0..315360000.).contains(&secs)).then_some(secs as u64)
}
#[cfg(target_os = "macos")]
fn power() -> Option<bool> {
    use objc2_io_kit::{IOPSCopyPowerSourcesInfo, IOPSGetProvidingPowerSourceType};
    // A fresh IOKit snapshot avoids starting a process on every sample.
    // Never reuse an AC reading from before a change of power source.
    let snapshot = IOPSCopyPowerSourcesInfo()?;
    // SAFETY: The non-null snapshot was returned by IOPSCopyPowerSourcesInfo
    // and is retained for the duration of the call.
    let value = unsafe { IOPSGetProvidingPowerSourceType(Some(&snapshot)) }?;
    mac_power_source(&value.to_string())
}
#[cfg(target_os = "macos")]
fn mac_power_source(source: &str) -> Option<bool> {
    use objc2_io_kit::{kIOPMACPowerKey, kIOPMBatteryPowerKey};
    if source.as_bytes() == kIOPMACPowerKey.to_bytes() {
        Some(true)
    } else if source.as_bytes() == kIOPMBatteryPowerKey.to_bytes() {
        Some(false)
    } else {
        // UPS and unrecognized sources cannot establish AC availability.
        None
    }
}
#[cfg(target_os = "macos")]
fn hot() -> bool {
    use objc2_foundation::{NSProcessInfo, NSProcessInfoThermalState};
    NSProcessInfo::processInfo().thermalState().0 >= NSProcessInfoThermalState::Serious.0
}
#[cfg(target_os = "linux")]
pub fn inactivity() -> Option<u64> {
    let session = std::env::var("XDG_SESSION_ID").ok()?;
    if !kithrail_core::valid_name(&session) || session.starts_with('-') {
        return None;
    }
    let raw = sensor_output(
        "/usr/bin/loginctl",
        &[
            "show-session",
            &session,
            "-p",
            "IdleHint",
            "-p",
            "IdleSinceHintMonotonic",
        ],
    )?;
    if raw.lines().any(|s| s == "IdleHint=no") {
        return Some(0);
    }
    if !raw.lines().any(|s| s == "IdleHint=yes") {
        return None;
    }
    let since = raw
        .lines()
        .find_map(|s| s.strip_prefix("IdleSinceHintMonotonic="))?
        .parse::<u64>()
        .ok()?;
    if since == 0 {
        return None;
    }
    let mut ts = std::mem::MaybeUninit::<libc::timespec>::zeroed();
    // SAFETY: clock_gettime writes a timespec on success.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, ts.as_mut_ptr()) } != 0 {
        return None;
    }
    Some((unsafe { ts.assume_init() }.tv_sec as u64).saturating_sub(since / 1_000_000))
}
#[cfg(target_os = "linux")]
fn power() -> Option<bool> {
    let mut battery = false;
    let mut mains = false;
    for entry in std::fs::read_dir("/sys/class/power_supply").ok()?.flatten() {
        let p = entry.path();
        match std::fs::read_to_string(p.join("type")).ok()?.trim() {
            "Battery" => battery = true,
            "Mains" | "USB" | "USB_C" | "USB_PD" => {
                mains = true;
                if std::fs::read_to_string(p.join("online")).ok()?.trim() == "1" {
                    return Some(true);
                }
            }
            _ => {}
        }
    }
    if battery || mains {
        Some(false)
    } else {
        Some(true)
    }
}
#[cfg(target_os = "linux")]
fn hot() -> bool {
    false
}

// XNU exports a dispatch pressure bit, with 1 meaning normal. Treat
// warning, urgent and critical as reasons to stop dispatch. A missing
// sensor never enables an explicitly mapped model.
#[cfg(target_os = "macos")]
pub(crate) fn mac_pressure() -> Option<bool> {
    let mut level = 0u32;
    let mut len = std::mem::size_of_val(&level);
    // SAFETY: this is a read-only sysctl. The output is one u32 and the
    // kernel receives its exact capacity in bytes.
    let status = unsafe {
        libc::sysctlbyname(
            c"kern.memorystatus_vm_pressure_level".as_ptr(),
            std::ptr::addr_of_mut!(level).cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && len == std::mem::size_of_val(&level) && level != 0).then_some(level != 1)
}

pub struct Monitor {
    system: System,
    temperatures: thermal::Probe,
    // Windows uses persistent performance counters, sampled across polls.
    #[cfg(windows)]
    gpus: Option<Gpus>,
}
#[cfg(target_os = "linux")]
pub(crate) fn linux_model_fits(required_mib: u32) -> Result<bool> {
    let mut host = System::new()?;
    host.refresh_memory();
    let mut memory = Health {
        total_mib: host.total_memory() / 1048576,
        free_mib: host.available_memory() / 1048576,
        ..Default::default()
    };
    linux::constrain(&mut memory);
    Ok(!memory.memory_pressure && memory.free_mib >= u64::from(required_mib))
}

impl Monitor {
    pub fn new() -> Result<Self> {
        Self::new_observed(|_| {})
    }

    /// Report only fixed probe names, never device paths or raw readings.
    pub fn new_observed(mut stage: impl FnMut(&'static str)) -> Result<Self> {
        stage("system initialization");
        let mut system = System::new()?;
        // Frequency polling can require a slow per-core device read. We
        // only use the utilization and number of processors for dispatch.
        stage("processor initialization");
        system.refresh_cpu_usage();
        stage("thermal sensor initialization");
        let temperatures = thermal::Probe::new();
        stage("graphics initialization");
        Ok(Self {
            system,
            temperatures,
            #[cfg(windows)]
            gpus: Gpus::new().ok(),
        })
    }
    pub fn sample(&mut self) -> Health {
        self.sample_observed(|_| {})
    }
    pub fn sample_observed(&mut self, mut stage: impl FnMut(&'static str)) -> Health {
        stage("memory");
        self.system.refresh_memory();
        stage("processor");
        self.system.refresh_cpu_usage();
        stage("power");
        let on_ac = power();
        stage("thermal state");
        let hot = hot();
        stage("session");
        let mut h = Health {
            cores: self.system.cpus().len().min(u16::MAX as usize) as u16,
            cpu_pct: self.system.global_cpu_usage() as u8,
            total_mib: self.system.total_memory() / 1048576,
            free_mib: self.system.available_memory() / 1048576,
            on_ac,
            hot,
            idle_secs: inactivity(),
            ..Health::pending()
        };
        stage("memory pressure");
        #[cfg(target_os = "macos")]
        {
            h.memory_pressure = mac_pressure().unwrap_or(false);
        }
        #[cfg(target_os = "linux")]
        linux::constrain(&mut h);
        stage("graphics");
        // A prior utilization value may survive a failed device property
        // read on Unix. Collect a new list without any cached utilization.
        #[cfg(not(windows))]
        let graphics = Gpus::new_with_refreshed_list().ok();
        #[cfg(not(windows))]
        let devices = graphics.as_ref();
        #[cfg(windows)]
        let devices = {
            if let Some(gs) = &mut self.gpus {
                gs.refresh(true);
            }
            self.gpus.as_ref()
        };
        if let Some(gs) = devices {
            for g in gs {
                h.graphics_reading(g.model().or_else(|| g.vendor()).unwrap_or("GPU"), g.usage());
            }
        }
        self.temperatures.apply(&mut h, Instant::now);
        h
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn slow_or_failed_session_probes_cannot_block_the_next_sample() {
        let start = Instant::now();
        assert!(sensor_output("/bin/sleep", &["10"]).is_none());
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(sensor_output("/bin/sleep", &["invalid"]).is_none());
        assert_eq!(
            sensor_output("/bin/echo", &["available"]).as_deref(),
            Some("available\n")
        );
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn only_an_exact_native_ac_reading_allows_ac_only_work() {
        assert_eq!(mac_power_source("AC Power"), Some(true));
        assert_eq!(mac_power_source("Battery Power"), Some(false));
        for name in ["", "UPS Power", "No AC Power", "AC Power (unknown)"] {
            assert_eq!(mac_power_source(name), None);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "compare local power readings on a Mac with a stable power source"]
    fn compare_mac_power_samples() -> Result<()> {
        let mut native = Vec::new();
        let mut command = Vec::new();
        for _ in 0..31 {
            let at = Instant::now();
            let reading = power();
            native.push(at.elapsed());
            let at = Instant::now();
            let output = sensor_output("/usr/bin/pmset", &["-g", "batt"])
                .ok_or_else(|| anyhow::anyhow!("system power report unavailable"))?;
            command.push(at.elapsed());
            let first = output.lines().next().unwrap_or_default();
            let expected = match first {
                "Now drawing from 'AC Power'" => Some(true),
                "Now drawing from 'Battery Power'" => Some(false),
                "Now drawing from 'UPS Power'" => None,
                _ => anyhow::bail!("unknown system power report"),
            };
            assert_eq!(reading, expected);
        }
        for (name, mut samples) in [("IOKit", native), ("pmset", command)] {
            samples.sort();
            eprintln!("{name} median {:?}, maximum {:?}", samples[15], samples[30]);
        }
        Ok(())
    }

    #[test]
    #[ignore = "read native hardware on a disposable runner"]
    fn native_resource_sample() -> Result<()> {
        let (send, recv) = std::sync::mpsc::sync_channel(1);
        let started = Instant::now();
        std::thread::spawn(move || {
            let mut monitor = Monitor::new()?;
            eprintln!("Sensor initialization took {:?}", started.elapsed());
            for _ in 0..6 {
                let at = Instant::now();
                let health = monitor.sample();
                let elapsed = at.elapsed();
                eprintln!(
                    "Resource sample took {elapsed:?} power_known={} gpu_observed={} gpu_complete={} thermal_fresh={}",
                    health.on_ac.is_some(),
                    !health.gpu.is_empty(),
                    health.complete_gpu_reading(),
                    !health.thermal_pending
                );
                if elapsed < Duration::from_millis(700) && send.send(health).is_err() {
                    break;
                }
            }
            Ok::<_, anyhow::Error>(())
        });
        for _ in 0..3 {
            let left = Duration::from_secs(20).saturating_sub(started.elapsed());
            let health = recv.recv_timeout(left)?;
            assert_eq!(health.arch, std::env::consts::ARCH);
            assert!(
                health.cores > 0 && health.total_mib > 0 && health.free_mib <= health.total_mib
            );
        }
        Ok(())
    }

    #[test]
    fn incomplete_gpu_samples_cannot_establish_recovery() {
        let rules = Contribution {
            enabled: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut high = Health {
            total_mib: 8192,
            ..Health::default()
        };
        assert!(!high.complete_gpu_reading());
        high.graphics_reading("one", Some(90.));
        high.graphics_reading("two", Some(4.));
        high.track_pressure(&Health::default(), &rules, start);
        assert_eq!(high.gpu_pct, Some(90));
        assert!(high.complete_gpu_reading() && high.gpu_pressure.is_some());
        for invalid in [
            None,
            Some(f32::NAN),
            Some(f32::INFINITY),
            Some(-1.),
            Some(101.),
        ] {
            let mut low = Health {
                total_mib: 8192,
                ..Health::default()
            };
            low.graphics_reading("one", Some(2.5));
            low.graphics_reading("two", invalid);
            low.track_pressure(&high, &rules, start + Duration::from_secs(45));
            assert!(!low.complete_gpu_reading());
            assert_eq!(low.gpu_pct, Some(2));
            assert!(low.gpu_pressure.is_some());
        }
    }

    #[test]
    fn provider_ceilings_default_independently_and_reject_invalid_limits() -> Result<()> {
        let previous: Contribution = serde_json::from_str(r#"{"slots":8}"#)?;
        assert_eq!(previous.provider_slots, ProviderSlots::default());
        let mut edited: Contribution =
            serde_json::from_str(r#"{"slots":3,"provider_slots":{"codex":2,"local":16}}"#)?;
        edited.check()?;
        assert_eq!(edited.provider_slots.limit("codex"), 2);
        assert_eq!(edited.provider_slots.limit("local"), 16);
        assert_eq!(edited.provider_slots.limit("claude"), 1);
        assert_eq!(edited.provider_slots.limit("cursor"), 1);
        assert_eq!(edited.provider_slots.limit("other"), 0);
        assert_eq!(
            serde_json::from_value::<Contribution>(serde_json::to_value(&edited)?)?,
            edited
        );
        assert!(serde_json::from_str::<Contribution>(r#"{"provider_slots":{"other":1}}"#).is_err());
        for bad in [17, 255] {
            edited.provider_slots.cursor = bad;
            assert!(edited.check().is_err());
        }
        Ok(())
    }

    #[test]
    fn zero_stops_hosted_starts_only_and_survives_a_settings_round_trip() -> Result<()> {
        let mut rules: Contribution =
            serde_json::from_str(r#"{"provider_slots":{"codex":0,"claude":0,"cursor":0}}"#)?;
        rules.check()?;
        let saved: Contribution = serde_json::from_value(serde_json::to_value(&rules)?)?;
        for name in ["codex", "claude", "cursor"] {
            assert!(saved.provider_slots.paused(name));
        }
        assert!(!saved.provider_slots.paused("local"));
        rules.provider_slots.local = 0;
        assert!(rules.check().is_err());
        rules.provider_slots.local = 1;
        rules.slots = 0;
        assert!(rules.check().is_err());
        Ok(())
    }

    #[test]
    fn cpu_pressure_blocks_new_work_but_not_a_read_only_receipt() {
        let mut c = Contribution {
            enabled: true,
            ..Default::default()
        };
        let mut h = Health {
            on_ac: Some(true),
            free_mib: 8192,
            cpu_pct: 100,
            idle_secs: Some(900),
            ..Default::default()
        };
        assert_eq!(c.blocked(&h, 0, false), Some(Contribution::CPU_LIMIT));
        assert_eq!(c.receipt_blocked(&h, 0), None);
        h.hot = true;
        assert!(c.receipt_blocked(&h, 0).is_some());
        h.hot = false;
        h.on_ac = Some(false);
        assert!(c.receipt_blocked(&h, 0).is_some());
        h.on_ac = Some(true);
        c.enabled = false;
        assert!(c.receipt_blocked(&h, 0).is_some());
    }

    #[test]
    fn brief_recoveries_do_not_reload_workers() {
        let c = Contribution {
            enabled: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut prior = Health::default();
        let mut sample = |n, cpu, gpu| {
            let mut h = Health {
                on_ac: Some(true),
                free_mib: 4096,
                idle_secs: Some(600),
                cpu_pct: cpu,
                gpu_pct: Some(gpu),
                ..Default::default()
            };
            h.track_pressure(&prior, &c, start + Duration::from_secs(n));
            prior = h.clone();
            h
        };
        assert!(c.blocked(&sample(0, 10, 10), 0, true).is_none());
        assert_eq!(c.blocked(&sample(1, 85, 10), 0, true), Some("CPU limit"));
        assert_eq!(
            c.blocked(&sample(4, 30, 10), 0, true),
            Some("Waiting for CPU load to settle")
        );
        assert_eq!(c.blocked(&sample(9, 90, 10), 0, true), Some("CPU limit"));
        assert!(c.blocked(&sample(23, 30, 10), 0, true).is_some());
        assert!(c.blocked(&sample(24, 30, 10), 0, true).is_none());
        assert_eq!(c.blocked(&sample(25, 30, 90), 0, true), Some("GPU limit"));
        let recovering = sample(26, 30, 25);
        assert_eq!(
            c.blocked(&recovering, 0, true),
            Some("Waiting for GPU load to settle")
        );
        assert!(c.blocked(&recovering, 0, false).is_none());
        assert!(c.blocked(&sample(40, 30, 25), 0, true).is_none());
    }
    #[test]
    fn memory_warning_waits_for_recovery_then_reduces_reload_frequency() {
        let c = Contribution {
            enabled: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut prior = Health::default();
        let mut sample = |secs, memory_pressure, free_mib| {
            let mut h = Health {
                memory_pressure,
                free_mib,
                on_ac: Some(true),
                idle_secs: Some(601),
                ..Default::default()
            };
            h.track_pressure(&prior, &c, start + Duration::from_secs(secs));
            prior = h.clone();
            h
        };
        assert_eq!(sample(0, false, 4096).memory_retry_secs, 0);
        assert_eq!(sample(1, true, 4096).memory_retry_secs, 15);
        assert_eq!(sample(8, true, 4096).memory_retry_secs, 15);
        let clearing = sample(22, false, 4096);
        assert_eq!(clearing.memory_retry_secs, 1);
        for local in [false, true] {
            assert_eq!(
                c.blocked(&clearing, 0, local),
                Some("Waiting for memory to settle")
            );
        }
        assert!(c.blocked(&sample(23, false, 4096), 0, true).is_none());
        assert_eq!(sample(25, false, 900).memory_retry_secs, 30);
        let mut now = 56;
        for delay in [60, 120, 240, 300, 300] {
            assert_eq!(sample(now, true, 4096).memory_retry_secs, delay);
            now += u64::from(delay) + 1;
        }
        assert!(c.blocked(&sample(now, false, 4096), 0, false).is_none());
        assert_eq!(sample(now + 601, true, 4096).memory_retry_secs, 15);
    }
    #[test]
    fn a_missing_sample_cannot_clear_a_cpu_or_gpu_cooldown() {
        let rules = Contribution {
            enabled: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut previous = Health::default();
        let mut sample = |secs, mut h: Health| {
            h.track_pressure(&previous, &rules, start + Duration::from_secs(secs));
            previous = h.clone();
            h
        };
        let good = Health {
            free_mib: 8192,
            gpu_pct: Some(10),
            ..Default::default()
        };
        let unavailable = Health {
            gpu_pct: None,
            ..good.clone()
        };
        assert!(sample(0, unavailable.clone()).gpu_pressure.is_none());
        sample(
            1,
            Health {
                cpu_pct: 95,
                gpu_pct: Some(95),
                ..good.clone()
            },
        );
        let lost = sample(16, Health::default());
        assert!(lost.cpu_pressure.is_some() && lost.gpu_pressure.is_some());
        let recovering = sample(30, unavailable);
        assert!(recovering.cpu_pressure.is_some() && recovering.gpu_pressure.is_some());
        let cpu_only = sample(31, good.clone());
        assert!(cpu_only.cpu_pressure.is_none() && cpu_only.gpu_pressure.is_some());
        assert!(sample(45, good).gpu_pressure.is_none());
    }
    #[test]
    fn missed_sensor_samples_cannot_clear_memory_backoff() {
        let rules = Contribution {
            enabled: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut previous = Health::default();
        let mut sample = |secs, reading: Option<bool>| {
            let mut h = reading.map_or_else(Health::default, |memory_pressure| Health {
                memory_pressure,
                free_mib: 8192,
                ..Default::default()
            });
            h.track_pressure(&previous, &rules, start + Duration::from_secs(secs));
            previous = h.clone();
            h
        };
        assert_eq!(sample(0, None).memory_retry_secs, 0);
        assert_eq!(sample(1, Some(true)).memory_retry_secs, 15);
        assert_eq!(sample(15, Some(false)).memory_retry_secs, 1);
        let missing = sample(16, None);
        assert_eq!(
            rules.blocked(&missing, 0, true),
            Some("Waiting for a fresh system reading")
        );
        assert_eq!(sample(17, Some(false)).memory_retry_secs, 14);
        assert_eq!(sample(31, Some(false)).memory_retry_secs, 0);
        assert_eq!(sample(32, None).memory_retry_secs, 0);
        assert_eq!(sample(33, Some(true)).memory_retry_secs, 30);
        assert_eq!(sample(34, None).memory_retry_secs, 30);
        assert_eq!(sample(35, None).memory_retry_secs, 30);
        assert_eq!(sample(36, Some(false)).memory_retry_secs, 29);
    }

    #[test]
    fn operating_system_memory_pressure_stops_every_route() {
        let rules = Contribution {
            enabled: true,
            min_free_mib: 0,
            ..Default::default()
        };
        let mut h = Health {
            on_ac: Some(true),
            free_mib: 16384,
            idle_secs: Some(650),
            memory_pressure: true,
            ..Default::default()
        };
        assert_eq!(rules.blocked(&h, 0, true), Some("Memory pressure"));
        assert_eq!(rules.blocked(&h, 0, false), Some("Memory pressure"));
        h.memory_pressure = false;
        assert!(rules.blocked(&h, 0, true).is_none());
    }
    #[test]
    fn automatic_checks_use_the_idle_limit_even_without_a_model() {
        let mut c = Contribution {
            enabled: true,
            ..Default::default()
        };
        let mut h = Health {
            on_ac: Some(true),
            free_mib: 8192,
            gpu_pct: Some(95),
            ..Default::default()
        };
        for idle in [None, Some(0), Some(599)] {
            h.idle_secs = idle;
            assert_eq!(
                c.automatic_guest_blocked(&h, 0, false),
                Some("Waiting for inactivity")
            );
            assert_eq!(c.blocked(&h, 0, false), None);
        }
        h.idle_secs = Some(600);
        assert_eq!(c.automatic_guest_blocked(&h, 0, false), None);
        assert_eq!(c.automatic_guest_blocked(&h, 0, true), Some("GPU limit"));
        h.idle_secs = None;
        c.headless = true;
        assert_eq!(c.automatic_guest_blocked(&h, 0, false), None);
        c.headless = false;
        c.idle_seconds = 0;
        assert_eq!(c.automatic_guest_blocked(&h, 0, false), None);
        h.on_ac = Some(false);
        assert_eq!(
            c.automatic_guest_blocked(&h, 0, false),
            Some("AC power required")
        );
    }

    #[test]
    fn inactivity_power_and_pressure() {
        let c = Contribution {
            enabled: true,
            ..Default::default()
        };
        let mut h = Health {
            on_ac: Some(true),
            free_mib: 4096,
            idle_secs: Some(600),
            ..Default::default()
        };
        assert_eq!(c.blocked(&h, 0, true), None);
        h.idle_secs = Some(0);
        assert!(c.blocked(&h, 0, true).is_some());
        assert!(c.blocked(&h, 0, false).is_none());
        h.on_ac = None;
        assert_eq!(c.blocked(&h, 0, false), Some("Waiting for a power reading"));
        h.on_ac = Some(false);
        assert_eq!(c.blocked(&h, 0, false), Some("AC power required"));
        h.on_ac = Some(true);
        h.hot = true;
        assert!(c.blocked(&h, 0, false).is_some());
        h.hot = false;
        h.temperature = Some(86);
        assert!(c.blocked(&h, 0, false).is_some());
    }
}

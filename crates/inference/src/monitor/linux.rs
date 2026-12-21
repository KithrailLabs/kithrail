//! Linux v2 controllers apply to a hierarchy. A parent budget can be
//! exhausted by siblings even while the leaf and host show headroom.
//! See https://docs.kernel.org/admin-guide/cgroup-v2.html and
//! https://docs.kernel.org/accounting/psi.html .
use super::{Health, LinuxMemory};
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::ErrorKind,
    path::{Component, Path},
};

const MIB: u64 = 1 << 20;

fn optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn ceiling(path: &Path) -> Result<Option<u64>> {
    match optional(path)?.as_deref().map(str::trim) {
        None | Some("max") => Ok(None),
        Some(bytes) => Ok(Some(bytes.parse()?)),
    }
}

impl LinuxMemory {
    fn stalls(&mut self, file: &Path) {
        // PSI is optional. Skip an unrecognized sample without discarding
        // any enforced memory ceilings.
        let Ok(text) = fs::read_to_string(file) else {
            return;
        };
        for line in text.lines() {
            let mut fields = line.split_ascii_whitespace();
            let metric = match fields.next() {
                Some("some") => &mut self.some_bp,
                Some("full") => &mut self.full_bp,
                _ => continue,
            };
            if let Some(pct) = fields
                .find_map(|s| s.strip_prefix("avg10="))
                .and_then(|s| s.parse::<f64>().ok())
                && (0.0..=100.0).contains(&pct)
            {
                *metric = (*metric).max(Some((pct * 100.).round() as u16));
            }
        }
    }

    fn hierarchy(&mut self, root: &Path, membership: &Path) -> Result<()> {
        if !root.join("cgroup.controllers").try_exists()? {
            return Ok(());
        }
        let raw = fs::read_to_string(membership)?;
        let Some(path) = raw.lines().find_map(|s| s.strip_prefix("0::/")) else {
            return Ok(());
        };
        let path = Path::new(path);
        ensure!(
            path.components().all(|c| matches!(c, Component::Normal(_)))
                && path.components().count() <= 128,
            "unavailable cgroup namespace"
        );
        let leaf = root.join(path);
        ensure!(leaf.try_exists()?, "service cgroup no longer available");
        for relative in path.ancestors() {
            let dir = root.join(relative);
            self.stalls(&dir.join("memory.pressure"));
            // Treat memory.high as a scheduling constraint too. Loading
            // another model under active reclaim risks making the host lag.
            let max = ceiling(&dir.join("memory.max"))?;
            let high = ceiling(&dir.join("memory.high"))?;
            if let Some(limit) = max.into_iter().chain(high).min() {
                let current = optional(&dir.join("memory.current"))?
                    .context("missing memory.current")?
                    .trim()
                    .parse::<u64>()?;
                let left = limit.saturating_sub(current) / MIB;
                self.limit_mib = Some(self.limit_mib.unwrap_or(u64::MAX).min(limit / MIB));
                self.remaining_mib = Some(self.remaining_mib.unwrap_or(u64::MAX).min(left));
            }
        }
        Ok(())
    }
}

fn sample(health: &mut Health, root: &Path, membership: &Path, psi: &Path) {
    let mut scope = LinuxMemory {
        host_total_mib: health.total_mib,
        host_free_mib: health.free_mib,
        ..Default::default()
    };
    scope.stalls(psi);
    scope.unavailable = scope.hierarchy(root, membership).is_err();
    if let Some(ceiling) = scope.limit_mib {
        health.total_mib = health.total_mib.min(ceiling);
    }
    if let Some(left) = scope.remaining_mib {
        health.free_mib = health.free_mib.min(left);
    }
    // Kithrail policy, not kernel constants. Honor the same quiet retry
    // window as other memory warnings.
    health.memory_pressure |= scope.unavailable
        || scope.remaining_mib == Some(0)
        || scope.some_bp.is_some_and(|bp| bp >= 1000)
        || scope.full_bp.is_some_and(|bp| bp >= 100);
    health.linux_memory = Some(scope);
}

#[cfg(target_os = "linux")]
pub(super) fn constrain(h: &mut Health) {
    sample(
        h,
        Path::new("/sys/fs/cgroup"),
        Path::new("/proc/self/cgroup"),
        Path::new("/proc/pressure/memory"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_parent_caps_bound_leaf_and_free_space_separately() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let parent = root.join("team.slice");
        let leaf = parent.join("worker.service");
        fs::create_dir_all(&leaf)?;
        let membership = root.join("membership");
        fs::write(&membership, "0::/team.slice/worker.service\n")?;
        fs::write(root.join("cgroup.controllers"), "cpu memory")?;
        fs::write(parent.join("memory.high"), "max")?;
        fs::write(parent.join("memory.max"), (8192 * MIB).to_string())?;
        fs::write(parent.join("memory.current"), (7800 * MIB + 1).to_string())?;
        fs::write(leaf.join("memory.high"), (3072 * MIB).to_string())?;
        fs::write(leaf.join("memory.max"), (4096 * MIB).to_string())?;
        fs::write(leaf.join("memory.current"), (500 * MIB).to_string())?;
        let read = || {
            let mut h = Health {
                total_mib: 16384,
                free_mib: 9000,
                ..Default::default()
            };
            sample(&mut h, root, &membership, &root.join("no-psi"));
            h
        };
        let h = read();
        assert_eq!(
            (h.total_mib, h.free_mib, h.memory_pressure),
            (3072, 391, false)
        );
        assert_eq!(h.linux_memory.unwrap().host_free_mib, 9000);
        fs::write(leaf.join("memory.current"), (3073 * MIB).to_string())?;
        let h = read();
        assert!(h.memory_pressure && h.free_mib == 0);
        fs::write(leaf.join("memory.current"), "unknown")?;
        assert!(read().linux_memory.unwrap().unavailable);
        fs::write(&membership, "0::/../other")?;
        let h = read();
        assert!(h.memory_pressure && h.linux_memory.unwrap().unavailable);
        Ok(())
    }

    #[test]
    fn pressure_combines_optional_host_and_service_samples() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        fs::write(root.join("membership"), "0::/\n")?;
        fs::write(root.join("cgroup.controllers"), "memory")?;
        let psi = root.join("psi");
        let local = root.join("memory.pressure");
        let read = || {
            let mut h = Health {
                total_mib: 16384,
                free_mib: 8000,
                ..Default::default()
            };
            sample(&mut h, root, &root.join("membership"), &psi);
            h
        };
        assert!(!read().memory_pressure);
        fs::write(&psi, "some avg10=9.99 avg60=27.00\nfull avg10=0.99\n")?;
        fs::write(&local, "some avg10=nan\nfull avg10=4.00\n")?;
        let h = read();
        assert!(h.memory_pressure);
        let detail = h.linux_memory.unwrap();
        assert_eq!((detail.full_bp, detail.some_bp), (Some(400), Some(999)));
        fs::write(&local, "full avg10=0.01")?;
        assert!(!read().memory_pressure);
        fs::write(&psi, "some avg10=10.00")?;
        assert!(read().memory_pressure);
        Ok(())
    }
}

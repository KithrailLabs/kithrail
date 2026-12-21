//! Read-only copy of the limits enforced by the Linux VM service. A host
//! administrator owns these values. The copy can prevent dispatch, never
//! override a local limit or authorize anything on the privileged side.
use super::*;

#[derive(serde::Serialize, serde::Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ceilings {
    cores: u16,
    memory_mib: u32,
    disk_mib: u32,
    pids: u32,
    seconds: u32,
}

impl Ceilings {
    #[cfg(any(target_os = "linux", test))]
    fn parse(bytes: &[u8]) -> Result<Self> {
        let caps: Self = serde_json::from_slice(bytes)?;
        Limits {
            cores: caps.cores,
            memory_mib: caps.memory_mib,
            disk_mib: caps.disk_mib,
            pids: caps.pids,
            seconds: caps.seconds,
            ..Default::default()
        }
        .check()?;
        Ok(caps)
    }
    pub(super) fn issue(&self, local: &Limits) -> Option<String> {
        let mut over = vec![];
        for (label, requested, limit) in [
            ("CPU cores", u32::from(local.cores), u32::from(self.cores)),
            ("memory in MiB", local.memory_mib, self.memory_mib),
            ("disk in MiB", local.disk_mib, self.disk_mib),
            ("processes", local.pids, self.pids),
            ("time in seconds", local.seconds, self.seconds),
        ] {
            if requested > limit {
                over.push(format!("{label} ({requested} requested, {limit} allowed)"));
            }
        }
        (!over.is_empty()).then(||format!("Guest settings exceed Linux host limits for {}. Review this computer’s settings or use a suitable peer.",over.join(", ")))
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn host_limits() -> Result<Option<Ceilings>> {
    use std::os::unix::fs::MetadataExt;
    let path = Path::new("/var/lib/kithrail/image/host-limits.json");
    let meta = match std::fs::symlink_metadata(path) {
        Ok(meta) => meta,
        // Older host kits have no public inventory. The service always
        // verifies the boot request against its own root-only policy.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(
        meta.is_file() && meta.uid() == 0 && meta.mode() & 0o022 == 0 && meta.len() <= 1024,
        "invalid host inventory"
    );
    Ceilings::parse(&std::fs::read(path)?).map(Some)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn host_limits() -> Result<Option<Ceilings>> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn linux_ceiling_diagnostics_do_not_adjust_or_authorize_local_limits() -> Result<()> {
        let caps = Ceilings::parse(
            br#"{"cores":2,"memory_mib":1024,"disk_mib":512,"pids":128,"seconds":600}"#,
        )?;
        let mut local = Limits::default();
        assert!(caps.issue(&local).is_none());
        local.memory_mib = 2048;
        local.transfer_mib = 16384;
        local.disk_mib = 65536;
        let issue = caps.issue(&local).unwrap();
        assert!(
            issue.contains("2048 requested, 1024 allowed")
                && issue.contains("65536 requested, 512 allowed")
        );
        assert!(!issue.contains("16384"));
        assert_eq!(local.disk_mib, 65536);
        assert!(
            Ceilings::parse(
                br#"{"cores":0,"memory_mib":1024,"disk_mib":512,"pids":128,"seconds":600}"#
            )
            .is_err()
        );
        assert!(Ceilings::parse(br#"{"uid_start":1000}"#).is_err());
        Ok(())
    }
}

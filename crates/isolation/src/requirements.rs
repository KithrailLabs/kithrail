//! One compatibility test for enrollment, scheduling and the dashboard.
//! Temporary pressure and signed input availability are checked separately.
use super::{Config, Limits};
use anyhow::{Result, bail};
use kithrail_core::{Map, ProjectSpec};
use serde::Serialize;

#[derive(Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GapKind {
    Architecture,
    Toolchain,
    Limit,
}

#[derive(Serialize, Debug)]
pub struct GuestGap {
    pub kind: GapKind,
    pub detail: String,
}

impl Limits {
    pub fn gaps(&self, spec: &ProjectSpec, tools: &Map<String>) -> Vec<GuestGap> {
        let mut gaps = Vec::new();
        let arch = std::env::consts::ARCH;
        if !spec.architecture.is_empty() && spec.architecture != arch {
            gaps.push(GuestGap {
                kind: GapKind::Architecture,
                detail: format!("Requires {}. This computer uses {arch}.", spec.architecture),
            });
        }
        let min = &spec.guest_requirements;
        for (label, required, current, units) in [
            (
                "Writable disk",
                spec.min_disk_mib,
                u64::from(self.disk_mib),
                " MiB",
            ),
            (
                "File transfers",
                min.transfer_mib.into(),
                self.transfer_mib.into(),
                " MiB",
            ),
            (
                "Memory",
                min.memory_mib.into(),
                self.memory_mib.into(),
                " MiB",
            ),
            ("CPU cores", min.cores.into(), self.cores.into(), ""),
            ("Processes", min.pids.into(), self.pids.into(), ""),
            ("Time", min.seconds.into(), self.seconds.into(), " s"),
        ] {
            if current < required {
                gaps.push(GuestGap {
                    kind: GapKind::Limit,
                    detail: format!(
                        "{label} · {required}{units} required, {current}{units} allowed"
                    ),
                });
            }
        }
        for (name, version) in &spec.toolchains {
            let installed = tools.get(name);
            if installed != Some(version) {
                gaps.push(GuestGap {
                    kind: GapKind::Toolchain,
                    detail: match installed {
                        Some(actual) => format!("{name} · {version} required, {actual} installed"),
                        None => format!("{name} · {version} missing"),
                    },
                });
            }
        }
        gaps
    }
}

impl Config {
    pub fn gaps(&self, spec: &ProjectSpec) -> Vec<GuestGap> {
        let tools = if spec.toolchains.is_empty() {
            Map::new()
        } else {
            self.inventory()
        };
        let mut gaps = self.limits.gaps(spec, &tools);
        let scene = spec.checks.iter().any(|c| c.capture_after_stdout.is_some());
        if !spec.protected_paths.is_empty() || scene {
            let manifest = std::fs::read(self.image.join("image.json"))
                .ok()
                .and_then(|raw| serde_json::from_slice::<super::Manifest>(&raw).ok());
            if !spec.protected_paths.is_empty()
                && manifest.as_ref().is_none_or(|m| m.protected_inputs != 1)
            {
                gaps.push(GuestGap {
                    kind: GapKind::Toolchain,
                    detail: "Choose an updated guest image with protected input monitoring.".into(),
                });
            }
            if scene && manifest.as_ref().is_none_or(|m| m.display_cue != 1) {
                gaps.push(GuestGap {
                    kind: GapKind::Toolchain,
                    detail: "Choose an updated guest image that waits for the requested scene before capture.".into(),
                });
            }
        }
        gaps
    }
    pub fn compatible(&self, spec: &ProjectSpec) -> bool {
        self.gaps(spec).is_empty()
    }
    pub fn require_compatible(&self, spec: &ProjectSpec) -> Result<()> {
        let issues = self.gaps(spec);
        if !issues.is_empty() {
            let details = issues.into_iter().map(|i| i.detail).collect::<Vec<_>>();
            bail!("Incompatible guest. {}", details.join(" · "));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_core::GuestRequirements;

    #[test]
    fn all_shortfalls_are_explained_and_a_perfect_match_is_enough() {
        let mut spec = ProjectSpec::observe("Test", "Test requirements");
        spec.architecture = "another_arch".into();
        spec.min_disk_mib = 513;
        spec.guest_requirements = GuestRequirements {
            cores: 3,
            memory_mib: 1025,
            pids: 129,
            seconds: 601,
            transfer_mib: 257,
        };
        spec.toolchains = [("git".into(), "2".into()), ("rust".into(), "3".into())].into();
        let tools = [("git".into(), "1".into())].into();
        let gaps = Limits::default().gaps(&spec, &tools);
        assert_eq!(gaps.len(), 9);
        assert_eq!(gaps[0].kind, GapKind::Architecture);
        assert_eq!(gaps.iter().filter(|g| g.kind == GapKind::Limit).count(), 6);
        assert!(
            gaps.iter()
                .any(|g| g.detail.contains("257 MiB required, 256 MiB allowed"))
        );
        assert!(
            gaps.iter()
                .any(|g| g.detail.contains("2 required, 1 installed"))
        );
        assert!(gaps.iter().any(|g| g.detail.contains("rust · 3 missing")));
        let limits = Limits {
            disk_mib: 513,
            cores: 3,
            memory_mib: 1025,
            pids: 129,
            seconds: 601,
            transfer_mib: 257,
            ..Default::default()
        };
        spec.architecture = std::env::consts::ARCH.into();
        assert!(limits.gaps(&spec, &spec.toolchains).is_empty());
    }

    #[test]
    fn scene_capture_requires_an_updated_appliance_and_preserves_old_specs() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            image: dir.path().into(),
            helper: dir.path().join("vm"),
            scratch: dir.path().into(),
            diagnostics: false,
            limits: Limits::default(),
        };
        let file = config.image.join("image.json");
        let mut manifest = serde_json::json!({
            "version": 1, "source_layer": 1, "arch": std::env::consts::ARCH,
            "kernel_sha256":"kernel", "initrd_sha256":"init", "protected_inputs":1,
        });
        std::fs::write(&file, manifest.to_string()).unwrap();
        let mut spec = ProjectSpec::observe("Display", "Inspect a rendered menu");
        spec.checks.push(kithrail_core::Check {
            name: "menu".into(),
            repo: "game".into(),
            argv: vec!["launch".into()],
            visual: true,
            capture_after_stdout: None,
            expected_stdout: None,
        });
        assert!(config.compatible(&spec));
        spec.checks[0].capture_after_stdout = Some("Ready".into());
        assert_eq!(config.gaps(&spec).len(), 1);
        assert!(
            config
                .require_compatible(&spec)
                .unwrap_err()
                .to_string()
                .contains("requested scene")
        );
        for version in [0, 1, 2] {
            manifest["display_cue"] = version.into();
            std::fs::write(&file, manifest.to_string()).unwrap();
            assert_eq!(config.compatible(&spec), version == 1);
        }
    }

    #[test]
    fn a_slim_image_can_plan_but_cannot_validate_the_pilot() {
        let spec: ProjectSpec =
            serde_json::from_str(include_str!("../../../examples/game-pilot.json")).unwrap();
        let gaps = Limits::default().gaps(&spec, &Map::new());
        for (label, minimum) in [
            ("Writable disk", "65536 MiB"),
            ("File transfers", "65536 MiB"),
            ("Memory", "5632 MiB"),
        ] {
            assert!(
                gaps.iter()
                    .any(|g| g.detail.contains(label) && g.detail.contains(minimum)),
                "{label}"
            );
        }
        assert!(
            gaps.iter()
                .any(|g| g.detail.contains("4.7.2-standard missing"))
        );
        assert!(gaps.iter().any(|g| g.detail.contains("1.99.1 missing")));
    }
}

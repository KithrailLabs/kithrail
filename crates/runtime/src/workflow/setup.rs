//! Local prerequisites can disappear after dispatch. Check them before a
//! claim spends a turn and again while preparing the first workspace.
use super::*;
use std::io::ErrorKind;

const COOLDOWN: u64 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    Checkout,
    Capacity,
    CargoRequired,
    CargoStale,
}

impl Hold {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Checkout => {
                "Waiting for the approved checkout. Reconnect its drive or restore the project folder."
            }
            Self::Capacity => {
                "Waiting for private guest storage or memory. This computer will retry automatically."
            }
            Self::CargoRequired => {
                "Prepare Rust dependencies in Projects for the selected workspace packages on this computer."
            }
            Self::CargoStale => {
                "The pinned Cargo.lock files or package selection changed. In Projects, refresh Rust dependencies or remove the registry if no workspace packages are selected."
            }
        }
    }

    fn key(project: &str) -> String {
        format!("guest-capacity-until/v1/{project}")
    }

    // Only probe explicitly approved roots. A missing binding, symlink,
    // inaccessible directory or missing Git revision still needs inspection.
    pub(crate) fn missing(a: &Assignment) -> bool {
        !a.replicated_input
            && a.spec.repos.iter().any(|r| {
                a.roots.get(&r.name).is_some_and(|path| {
                    path.is_absolute()
                        && path
                            .symlink_metadata()
                            .is_err_and(|e| e.kind() == ErrorKind::NotFound)
                })
            })
    }

    pub(crate) fn active(db: &Store, project: &str, a: &Assignment, at: u64) -> Option<Self> {
        if Self::missing(a) {
            return Some(Self::Checkout);
        }
        // Ignore old timers after clock rollback. A newly mounted checkout
        // needs no timer at all, including immediately after a restart.
        let until = db.local::<u64>(&Self::key(project)).ok()??;
        (until > at && until <= at.saturating_add(COOLDOWN)).then_some(Self::Capacity)
    }

    pub(crate) fn defer(self, db: &Store, project: &str, at: u64) -> Result<()> {
        if self == Self::Capacity {
            db.set_local(&Self::key(project), &at.saturating_add(COOLDOWN))?;
        }
        Ok(())
    }

    /// Restrict this classification to the first guest, before generation.
    /// Do not infer host conditions from guest or provider error strings.
    pub(crate) fn boot_error(error: anyhow::Error) -> anyhow::Error {
        if error
            .downcast_ref::<std::io::Error>()
            .is_some_and(|e| matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::OutOfMemory))
        {
            error.context(Self::Capacity)
        } else {
            error
        }
    }
}

impl std::fmt::Display for Hold {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for Hold {}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_identity::Identity;

    #[test]
    fn only_host_capacity_failures_defer_the_project_and_the_timer_is_bounded() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let who = Identity::generate();
        let open = || Store::open(dir.path().join("state.db"), who.clone());
        let db = open()?;
        let a = Assignment::new(ProjectSpec::observe("Routes", "Describe the timetable."));
        let failure = |kind| Hold::boot_error(std::io::Error::from(kind).into());
        for kind in [ErrorKind::StorageFull, ErrorKind::OutOfMemory] {
            assert_eq!(failure(kind).downcast_ref::<Hold>(), Some(&Hold::Capacity));
        }
        assert!(!failure(ErrorKind::PermissionDenied).is::<Hold>());
        assert!(!Hold::boot_error(anyhow::anyhow!("insufficient free disk")).is::<Hold>());
        let at = 1_000;
        Hold::Capacity.defer(&db, "one", at)?;
        drop(db);
        let db = open()?;
        assert_eq!(Hold::active(&db, "one", &a, at + 1), Some(Hold::Capacity));
        assert_eq!(Hold::active(&db, "two", &a, at + 1), None);
        assert_eq!(Hold::active(&db, "one", &a, at + COOLDOWN), None);
        assert_eq!(Hold::active(&db, "one", &a, at - 1), None);
        Ok(())
    }
}

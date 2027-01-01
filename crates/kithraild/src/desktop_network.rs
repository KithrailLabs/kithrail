//! The owner picks the transport when running `serve`. A desktop reconnect
//! only resumes that choice. Never store a relay URL or pass it to the UI.
use anyhow::{Result, ensure};
use kithrail_store::Store;
use serde::{Deserialize, Serialize};

pub(crate) const KEY: &str = "network/desktop-start/v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Mode {
    Direct,
    Offline,
    Manual,
}

impl Mode {
    pub(crate) fn explicit(offline: bool, loopback: bool, port: u16, relay: bool) -> Self {
        if offline {
            Self::Offline
        } else if loopback || port != 0 || relay {
            Self::Manual
        } else {
            Self::Direct
        }
    }

    pub(crate) fn resume(db: &Store, fresh: bool) -> Result<Self> {
        let saved = db.local::<Self>(KEY)?;
        // Old profiles can contain UDP port history from several different
        // launches. It does not tell us how the owner last ran the node.
        let mode = saved.unwrap_or(if fresh { Self::Direct } else { Self::Offline });
        ensure!(
            mode != Self::Manual,
            "Restart kithraild with its original custom network settings, then reconnect"
        );
        Ok(mode)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Args;
    use clap::Parser;
    use kithrail_identity::Identity;

    #[test]
    fn desktop_resume_cannot_override_the_saved_transport() {
        let launch = ["kithraild", "serve", "--resume-network"];
        assert!(Args::try_parse_from(launch).is_ok());
        for option in [
            "--offline",
            "--loopback",
            "--port=45220",
            "--relay=https://relay.example.org",
            "--handoff=another",
        ] {
            let result = Args::try_parse_from(launch.into_iter().chain([option]));
            assert!(matches!(
                result,
                Err(e) if e.kind() == clap::error::ErrorKind::ArgumentConflict
            ));
        }
    }

    #[test]
    fn only_a_new_or_explicitly_direct_profile_defaults_to_peers() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("profile"), Identity::generate())?;
        assert_eq!(Mode::resume(&db, true)?, Mode::Direct);
        db.set_local("network/udp-ports", &(1234_u16, 4321_u16))?;
        assert_eq!(Mode::resume(&db, false)?, Mode::Offline);
        for mode in [Mode::Direct, Mode::Offline] {
            db.set_local(KEY, &mode)?;
            assert_eq!(Mode::resume(&db, false)?, mode);
        }
        db.set_local(KEY, &Mode::Manual)?;
        assert!(Mode::resume(&db, false).is_err());
        db.set_local(KEY, &"unknown")?;
        assert!(Mode::resume(&db, false).is_err());
        Ok(())
    }

    #[test]
    fn custom_ports_relays_and_loopback_require_an_explicit_restart() {
        assert_eq!(Mode::explicit(false, false, 0, false), Mode::Direct);
        assert_eq!(Mode::explicit(true, false, 0, false), Mode::Offline);
        assert_eq!(Mode::explicit(false, true, 0, false), Mode::Manual);
        assert_eq!(Mode::explicit(false, false, 1, false), Mode::Manual);
        assert_eq!(Mode::explicit(false, false, 0, true), Mode::Manual);
        assert_eq!(Mode::explicit(true, false, 1, true), Mode::Offline);
    }
}

//! Exact license identifiers for model weights. These are separate from
//! source-code licensing, provider permissions and a model's output.
use crate::{Agent, ProjectSpec};
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt};

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ModelLicense {
    #[serde(rename = "Apache-2.0")]
    Apache2,
    #[serde(rename = "BSD-2-Clause")]
    Bsd2,
    #[serde(rename = "BSD-3-Clause")]
    Bsd3,
    #[serde(rename = "CC-BY-4.0")]
    CcBy4,
    #[serde(rename = "CC-BY-NC-4.0")]
    CcByNc4,
    #[serde(rename = "CC0-1.0")]
    Cc0,
    #[serde(rename = "ISC")]
    Isc,
    #[serde(rename = "MIT")]
    Mit,
}
impl ModelLicense {
    pub const ALL: [Self; 8] = [
        Self::Apache2,
        Self::Mit,
        Self::Bsd2,
        Self::Bsd3,
        Self::Isc,
        Self::Cc0,
        Self::CcBy4,
        Self::CcByNc4,
    ];
    pub fn id(self) -> &'static str {
        match self {
            Self::Apache2 => "Apache-2.0",
            Self::Bsd2 => "BSD-2-Clause",
            Self::Bsd3 => "BSD-3-Clause",
            Self::CcBy4 => "CC-BY-4.0",
            Self::CcByNc4 => "CC-BY-NC-4.0",
            Self::Cc0 => "CC0-1.0",
            Self::Isc => "ISC",
            Self::Mit => "MIT",
        }
    }
    pub fn parse(label: &str) -> Result<Self> {
        if let Some(license) = Self::ALL
            .into_iter()
            .find(|k| k.id().eq_ignore_ascii_case(label))
        {
            return Ok(license);
        }
        bail!(
            "Unrecognized or compound model license. Use weights with a single supported license and verifiable terms."
        )
    }
}
impl fmt::Display for ModelLicense {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// An explicitly empty set denies every local weight license. Missing settings
/// on upgrade take the conservative default. Wildcards and unknown IDs fail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModelLicenses(pub BTreeSet<ModelLicense>);
impl Default for ModelLicenses {
    fn default() -> Self {
        Self([ModelLicense::Apache2, ModelLicense::Mit].into())
    }
}
impl ModelLicenses {
    pub fn require(&self, license: ModelLicense, scope: &str) -> Result<()> {
        ensure!(
            self.0.contains(&license),
            "{scope} does not allow {license} model weights. Choose a permitted license or review the model license settings."
        );
        Ok(())
    }
}
impl ProjectSpec {
    pub fn model_licenses(&self) -> ModelLicenses {
        self.allowed_model_licenses.clone().unwrap_or_default()
    }
    pub fn require_license(&self, license: ModelLicense) -> Result<()> {
        self.model_licenses().require(license, "This project")
    }
    pub fn check_agent_license(&self, agent: &Agent) -> Result<()> {
        if agent.provider != "local" {
            return Ok(());
        }
        match agent.weight_license {
            Some(license) => self.require_license(license),
            // Keep canonical historical signed records replayable. An explicit
            // project rule requires an updated peer with a signed declaration.
            None if self.allowed_model_licenses.is_none() => Ok(()),
            None => bail!(
                "This project requires a declared model license. Reconnect the worker with a current Kithrail version."
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn license_ids_and_project_defaults_are_exact_and_backwards_compatible() -> Result<()> {
        let mut spec = ProjectSpec::observe("Demo", "Test model policy");
        let old = json!(spec);
        assert!(old.get("allowed_model_licenses").is_none());
        assert_eq!(serde_json::from_value::<ProjectSpec>(old)?, spec);
        for license in ModelLicense::ALL {
            assert_eq!(json!(license), json!(license.id()));
            assert_eq!(
                ModelLicense::parse(&license.id().to_ascii_lowercase())?,
                license
            );
            assert_eq!(
                spec.require_license(license).is_ok(),
                matches!(license, ModelLicense::Apache2 | ModelLicense::Mit)
            );
        }
        for invalid in [
            "*",
            "not-MIT",
            "MIT OR Apache-2.0",
            "MIT AND CC-BY-NC-4.0",
            "unknown",
            "MIT+",
            " MIT",
            "",
        ] {
            assert!(ModelLicense::parse(invalid).is_err());
            assert!(serde_json::from_value::<ModelLicenses>(json!([invalid])).is_err());
        }
        spec.allowed_model_licenses = Some(serde_json::from_value(json!(["MIT"]))?);
        assert!(spec.require_license(ModelLicense::Apache2).is_err());
        spec.require_license(ModelLicense::Mit)?;
        spec.allowed_model_licenses = Some(serde_json::from_value(json!([]))?);
        assert_eq!(json!(spec)["allowed_model_licenses"], json!([]));
        assert!(
            ModelLicense::ALL
                .into_iter()
                .all(|id| spec.require_license(id).is_err())
        );
        Ok(())
    }
}

//! Preview a project's minimum VM resources without granting it authority
//! over this device. The confirmation is bound to the inspected installation,
//! specification, current owner controls and resulting node-wide limits.
use super::*;
use kithrail_core::digest;
use kithrail_inference::Contribution;
use kithrail_runtime::ResourceLimits;

fn plan(d: &Value, project: &str, expected: Option<&str>) -> Result<Value> {
    let device = d["device"]["id"].as_str().context("missing local device")?;
    let spec: ProjectSpec = serde_json::from_value(d["view"]["spec"].clone())?;
    let settings: Contribution = serde_json::from_value(d["contribution"].clone())?;
    let mut limits: ResourceLimits = serde_json::from_value(d["resource_limits"].clone())?;
    let revision = digest(&(&settings, &limits));
    ensure!(
        d["view"]["project"] == project
            && d["spec_hash"] == digest(&spec)
            && d["limits_hash"] == revision,
        "refresh the project and device limits"
    );
    spec.require_pinned()?;
    let current = limits.guest.clone();
    let next = &mut limits.guest;
    let minimum = &spec.guest_requirements;
    next.cores = next.cores.max(minimum.cores);
    next.disk_mib = next
        .disk_mib
        .max(u32::try_from(spec.min_disk_mib).context("guest disk too large")?);
    next.memory_mib = next.memory_mib.max(minimum.memory_mib);
    next.seconds = next.seconds.max(minimum.seconds);
    next.pids = next.pids.max(minimum.pids);
    next.transfer_mib = next.transfer_mib.max(minimum.transfer_mib);
    next.check()?;
    let approval = digest(&(
        "fit-guest/v1",
        device,
        project,
        &d["spec_hash"],
        &revision,
        &next,
    ));
    let changed = digest(&current) != digest(next);
    if let Some(token) = expected {
        ensure!(
            !settings.enabled,
            "pause contributions before applying node-wide guest limits"
        );
        ensure!(
            token == approval,
            "project or node limits changed. Review a fresh preview"
        );
        ensure!(changed, "the guest already meets these limits");
        return Ok(
            json!({"op":"contribute","settings":settings,"limits":limits,"expected":revision}),
        );
    }
    Ok(json!({
        "project":project, "spec_hash":d["spec_hash"], "device":device, "limits_hash":revision,
        "scope":"All task guests on this device", "paused":!settings.enabled,
        "current":current, "proposed":next, "changed":changed, "approval":approval,
        "other_requirements":"Review architecture, tools, available memory and storage separately"
    }))
}

pub(crate) fn fit(dir: &Path, project: &str, expected: Option<&str>) -> Result<Value> {
    let proposal = plan(&status(dir, project)?, project, expected)?;
    if expected.is_none() {
        return Ok(proposal);
    }
    // The daemon rechecks the local revision under its configuration lock.
    rpc(dir, &proposal)?;
    Ok(json!({"project":project,"guest":proposal["limits"]["guest"],"applied":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_runtime::Settings;

    fn snapshot(settings: &Settings, spec: &ProjectSpec) -> Value {
        json!({"device":{"id":"node-a"},"view":{"project":"source","spec":spec},
            "spec_hash":digest(spec),"contribution":settings.contribution,
            "resource_limits":settings.limits(),"limits_hash":settings.limits_hash()})
    }

    #[test]
    fn fits_only_guest_minima_and_keeps_work_and_downloads_off() -> Result<()> {
        let settings = Settings::default();
        let mut spec = ProjectSpec::observe("Source", "Check only selected inputs");
        spec.min_disk_mib = 2048;
        spec.guest_requirements.memory_mib = 2048;
        spec.guest_requirements.seconds = 1200;
        spec.guest_requirements.transfer_mib = 192;
        let d = snapshot(&settings, &spec);
        let preview = plan(&d, "source", None)?;
        assert!(preview.get("op").is_none());
        assert_eq!(preview["changed"], true);
        assert_eq!(preview["current"], d["resource_limits"]["guest"]);
        let pin = preview["approval"].as_str().unwrap();
        let request = plan(&d, "source", Some(pin))?;
        assert_eq!(request["op"], "contribute");
        assert_eq!(request["expected"], d["limits_hash"]);
        assert_eq!(request["settings"], d["contribution"]);
        assert_eq!(request["settings"]["enabled"], false);
        let mut updated = settings;
        let guest = &mut updated.guest_defaults;
        guest.memory_mib = 2048;
        guest.seconds = 1200;
        guest.disk_mib = 2048;
        assert_eq!(guest.download_mib, 0);
        assert_eq!(guest.transfer_mib, 256);
        assert_eq!(request["limits"], json!(updated.limits()));
        assert_eq!(preview["proposed"], request["limits"]["guest"]);
        let after = snapshot(&updated, &spec);
        assert!(plan(&after, "source", Some(pin)).is_err());
        assert_eq!(plan(&after, "source", None)?["changed"], false);
        Ok(())
    }

    #[test]
    fn refuses_changed_device_scope_control_or_invalid_guest_limits() -> Result<()> {
        let mut settings = Settings::default();
        let mut spec = ProjectSpec::observe("Source", "Check inputs");
        spec.min_disk_mib = 2048;
        let mut d = snapshot(&settings, &spec);
        let preview = plan(&d, "source", None)?;
        let pin = preview["approval"].as_str();
        assert!(plan(&d, "other", pin).is_err());
        d["device"]["id"] = json!("node-b");
        assert!(plan(&d, "source", pin).is_err());
        settings.max_tokens /= 2;
        assert!(plan(&snapshot(&settings, &spec), "source", pin).is_err());
        settings = Settings::default();
        spec.vision.push('!');
        assert!(plan(&snapshot(&settings, &spec), "source", pin).is_err());
        settings.contribution.enabled = true;
        let running = snapshot(&settings, &spec);
        let other = plan(&running, "source", None)?;
        assert!(plan(&running, "source", other["approval"].as_str()).is_err());
        spec.min_disk_mib = u64::MAX;
        assert!(plan(&snapshot(&settings, &spec), "source", None).is_err());
        Ok(())
    }
}

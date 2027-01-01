//! The signed scheduler protocol never needs the scheduler's private key.
//! Select its exported public file here, outside the webview.
use super::*;
use serde::Serialize;
use std::{fs::OpenOptions, io::Read, path::Path};
use zeroize::Zeroizing;

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Terms {
    Personal,
    Volunteer,
    Reward,
    Funded,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    project: String,
    expected: String,
    mode: Terms,
    hours: u16,
    #[serde(default)]
    watch: bool,
}

fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && s.bytes().any(|c| c != b'0')
}

fn signer(data: &[u8]) -> Result<String> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Public<'a> {
        signer: &'a str,
    }
    let public = (data.len() <= 256)
        .then(|| serde_json::from_slice::<Public<'_>>(data).ok())
        .flatten()
        .filter(|p| digest(p.signer))
        .context("Choose the public scheduler JSON, never its private dispatch key")?;
    Ok(public.signer.into())
}

fn read_signer(path: &Path) -> Result<String> {
    ensure!(
        path.extension().is_some_and(|s| s == "json") && path.symlink_metadata()?.is_file(),
        "Choose a regular public JSON file"
    );
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 256,
        "Choose a small public JSON file"
    );
    let mut data = Zeroizing::new(Vec::with_capacity(257));
    file.take(257).read_to_end(&mut data)?;
    signer(&data)
}

impl Selection {
    fn check(&self) -> Result<()> {
        ensure!(
            identifier(&self.project) && digest(&self.expected) && (1..=24).contains(&self.hours),
            "Inspect an assigned project and choose between 1 and 24 hours"
        );
        Ok(())
    }
    fn choice(&self, public: &str) -> Value {
        json!({"project":self.project,"signer":public,"hours":self.hours,"mode":self.mode,"watch":self.watch})
    }
    fn request(&self, public: &str, approval: Option<&str>) -> Value {
        json!({"op":"farm","request":{"action":"pin","choice":self.choice(public),"approval":approval}})
    }
    fn review(&self, public: &str, current: &Value) -> Result<Review> {
        self.check()?;
        let device = current["device"]
            .as_str()
            .filter(|v| digest(v))
            .context("Unknown device")?;
        let token = current["approval"]
            .as_str()
            .filter(|v| digest(v))
            .context("Missing owner confirmation")?;
        ensure!(
            digest(public)
                && current["choice"] == self.choice(public)
                && current["project_spec"] == self.expected
                && current["policy"].as_str().is_some_and(digest),
            "The project or scheduler changed. Review its current scope"
        );
        let mut terms=match self.mode{
            Terms::Personal=>"Personal work. No KITH issuance.",
            Terms::Volunteer=>"Volunteer work. Time and compute are donated without KITH.",
            Terms::Reward=>"Test KITH eligibility. Payment depends on independent verification.",
            Terms::Funded=>"Funded work only. Verify that the scheduler checks prior reservation. No new KITH issuance.",
        }.to_string();
        let recipient = &current["recipient"];
        if matches!(self.mode, Terms::Reward | Terms::Funded) {
            let chain = recipient["chain_id"]
                .as_u64()
                .filter(|n| *n > 0)
                .context("Missing private chain")?;
            let address = recipient["address"]
                .as_str()
                .filter(|v| {
                    v.len() == 42
                        && v.starts_with("0x")
                        && v[2..].bytes().all(|c| c.is_ascii_hexdigit())
                })
                .context("Missing test wallet")?;
            terms.push_str(&format!("\nPrivate chain {chain} · recipient {address}\nOnly currently registered workers qualify. Registration changes require fresh approval."));
        } else {
            ensure!(recipient.is_null(), "Unexpected payment terms");
        }
        if self.watch {
            let name = current["inbox"]
                .as_str()
                .filter(|name| name.strip_prefix("farm-inbox-").is_some_and(digest))
                .context("Missing the approved private inbox")?;
            terms.push_str(&format!("\n\nStart a private local inbox in your Kithrail folder · {name}\nThe daemon will write device health there every second and consume local permits and stop requests until this pin ends, even if the dashboard closes."));
        } else {
            ensure!(current["inbox"].is_null(), "Unexpected inbox authority");
        }
        Ok(Review {
            title: "Pin this scheduler for the selected project?".into(),
            detail: format!(
                "Compare this entire public key with your trusted scheduler.\n{public}\n\nProject {}\nProject revision {}\nThis device {device}\n\nDuration · {} h from approval or until restart\n{terms}\n\nThis scheduler can select eligible local work within existing project and device limits. No additional spending is allowed. Stop or revoke it in Control center. A stopped objective stays on hold.",
                self.project, self.expected, self.hours
            ),
            button: "Pin scheduler",
            request: self.request(public, Some(token)),
        })
    }
}

async fn pin(window: &tauri::WebviewWindow, selection: Selection) -> Result<bool> {
    let _prompt = Prompt::claim()?;
    selection.check()?;
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_parent(window)
        .set_title("Select the scheduler’s public JSON file. Never select the private key.")
        .add_filter("Public scheduler", &["json"])
        .pick_file()
        .await
    else {
        return Ok(false);
    };
    let public = read_signer(file.path())?;
    let current = exchange(selection.request(&public, None)).await?;
    let review = selection.review(&public, &current)?;
    let Some(request) = present(window, review).await.map_err(anyhow::Error::msg)? else {
        return Ok(false);
    };
    let outcome = exchange(request).await?;
    ensure!(
        outcome["grants"].as_array().is_some_and(|rows| rows
            .iter()
            .any(|row| row["project"] == selection.project
                && row["signer"] == public
                && row["mode"] == json!(selection.mode))),
        "Check the current local scheduler before retrying"
    );
    Ok(true)
}

#[tauri::command]
pub async fn pin_farm_scheduler(
    window: tauri::WebviewWindow,
    selection: Selection,
) -> Result<bool, String> {
    pin(&window, selection).await.map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_exact_public_format_is_read() -> Result<()> {
        let key = "ab".repeat(32);
        let bytes = format!("{{\"signer\":\"{key}\"}}\n");
        assert_eq!(signer(bytes.as_bytes())?, key);
        for data in [
            format!("KR-DISP1{}", "secret".repeat(6)),
            format!("{{\"signer\":\"{key}\",\"key\":\"private\"}}"),
            format!("{{\"signer\":\"{key}\",\"signer\":\"{key}\"}}"),
            bytes.to_ascii_uppercase(),
            bytes.replace(&key, &"0".repeat(64)),
            format!("{bytes}{}", " ".repeat(256)),
        ] {
            assert!(
                !signer(data.as_bytes())
                    .unwrap_err()
                    .to_string()
                    .contains("secret")
            );
        }
        Ok(())
    }

    #[test]
    fn selection_cannot_supply_a_file_credential_or_approval() -> Result<()> {
        let settings =
            json!({"project":"alpha","expected":"f".repeat(64),"mode":"volunteer","hours":4});
        for field in [
            "path",
            "signer",
            "address",
            "chain_id",
            "approval",
            "prompt",
            "acknowledge_unpaid",
        ] {
            let mut changed = settings.clone();
            changed[field] = json!("injected");
            assert!(serde_json::from_value::<Selection>(changed).is_err());
        }
        for field in ["bad\nproject", "..", "", "fake · project"] {
            let mut invalid = settings.clone();
            invalid["project"] = json!(field);
            assert!(
                serde_json::from_value::<Selection>(invalid)?
                    .check()
                    .is_err()
            );
        }
        Ok(())
    }

    #[test]
    fn approval_binds_the_selected_file_policy_duration_payment_and_device() -> Result<()> {
        let mut selected = Selection {
            project: "alpha".into(),
            expected: "a".repeat(64),
            mode: Terms::Volunteer,
            hours: 3,
            watch: false,
        };
        let signer = "b".repeat(64);
        let mut preview = json!({
            "choice":selected.choice(&signer),"device":"c".repeat(64),
            "policy":"d".repeat(64),"project_spec":selected.expected,
            "approval":"e".repeat(64),"recipient":null
        });
        let review = selected.review(&signer, &preview)?;
        assert!(
            review.detail.contains("Volunteer")
                && review.detail.contains("3 h")
                && review.detail.contains(&signer)
                && review.detail.contains(&selected.expected)
        );
        assert_eq!(review.request["request"]["approval"], preview["approval"]);
        for field in [
            "device",
            "choice",
            "policy",
            "project_spec",
            "approval",
            "recipient",
        ] {
            let mut altered = preview.clone();
            altered[field] = json!("invalid");
            assert!(selected.review(&signer, &altered).is_err());
        }
        assert!(selected.review(&"f".repeat(64), &preview).is_err());
        selected.mode = Terms::Funded;
        assert!(selected.review(&signer, &preview).is_err());
        preview["choice"] = selected.choice(&signer);
        assert!(selected.review(&signer, &preview).is_err());
        let address = format!("0x{}", "12".repeat(20));
        preview["recipient"] = json!({"chain_id":82778318700545_u64,"address":address});
        let paid = selected.review(&signer, &preview)?;
        assert!(paid.detail.contains(&address) && paid.detail.contains("82778318700545"));
        selected.watch = true;
        assert!(selected.review(&signer, &preview).is_err());
        preview["choice"] = selected.choice(&signer);
        for name in ["relative", "../outside", "farm-inbox-../outside", "/tmp"] {
            preview["inbox"] = json!(name);
            assert!(selected.review(&signer, &preview).is_err());
        }
        preview["inbox"] = json!(format!("farm-inbox-{}", "b".repeat(64)));
        let watched = selected.review(&signer, &preview)?;
        assert!(watched.detail.contains("write device health"));
        assert_eq!(watched.request["request"]["choice"]["watch"], true);
        Ok(())
    }
}

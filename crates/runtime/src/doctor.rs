//! Read-only checks for a local installation. No identity, enrollment, login,
//! guest or inference session is created. A baseline is still required to
//! demonstrate that the actual virtualization service can run the project.
use anyhow::{Context, Result};
use kithrail_inference::{Model, catalog};
use kithrail_isolation::{Config, Limits, free_mib};
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

mod ceilings;
pub(super) use ceilings::host_limits;

pub(crate) struct PackagePaths {
    bin: PathBuf,
    resources: PathBuf,
    home: PathBuf,
}

/// Cheap presence check for dashboard refreshes. A matching length alone
/// never authorizes execution. Enrollment and worker launch verify the hash.
pub(super) fn weight_present(path: &Path, model: &Model) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == model.bytes)
}

impl PackagePaths {
    pub(crate) fn current(home: &Path) -> Result<Self> {
        let exe = std::env::current_exe()?;
        let bin = exe
            .parent()
            .context("missing installation directory")?
            .to_owned();
        let resources = bin.join(if cfg!(target_os = "macos") {
            "../Resources/kithrail"
        } else {
            "../share/kithrail"
        });
        Ok(Self {
            bin,
            resources,
            home: home.to_owned(),
        })
    }
    pub(crate) fn guest(&self, limits: &Limits) -> Config {
        let image = if cfg!(target_os = "linux") {
            PathBuf::from("/var/lib/kithrail/image")
        } else {
            self.resources.join("image")
        };
        Config {
            image,
            helper: self.bin.join("kithrail-vm"),
            scratch: self.home.join("guests"),
            diagnostics: false,
            limits: limits.clone(),
        }
    }
    pub(crate) fn backend(&self) -> &'static str {
        match std::fs::read_to_string(self.resources.join("local-backend"))
            .as_deref()
            .map(str::trim)
        {
            Ok("metal") if cfg!(target_os = "macos") => "metal",
            Ok("cuda") if cfg!(target_os = "linux") => "cuda",
            _ => "cpu",
        }
    }
    fn locations(&self, model: &Model) -> (PathBuf, Option<PathBuf>) {
        let cached = self
            .home
            .join("models")
            .join(format!("{}.gguf", model.sha256));
        // Imported weights remain tied to their private cache and receipt.
        let bundled = model
            .source
            .starts_with("https://")
            .then(|| self.resources.join("models").join(&model.file));
        (cached, bundled)
    }

    pub(crate) fn weights(&self, model: &Model) -> PathBuf {
        let (cache, bundle) = self.locations(model);
        if !weight_present(&cache, model)
            && let Some(bundle) = bundle
            && weight_present(&bundle, model)
        {
            return bundle;
        }
        cache
    }

    /// Prefer an existing authorized binding. A failed check can fall back
    /// only to the same approved digest, never a different model or a link.
    pub(super) async fn verified_weights(
        &self,
        model: &Model,
        bound: Option<&Path>,
    ) -> Result<Option<PathBuf>> {
        let (cache, bundle) = self.locations(model);
        let preferred = bound.filter(|_| bundle.is_some());
        let mut seen = std::collections::BTreeSet::new();
        let mut invalid = false;
        for path in preferred
            .into_iter()
            .chain([cache.as_path()])
            .chain(bundle.as_deref())
        {
            if matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
            {
                continue;
            }
            invalid = true;
            if weight_present(path, model)
                && let Ok(resolved) = path.canonicalize()
                && seen.insert(resolved.clone())
                && model.verify(path).await.is_ok()
            {
                return Ok(Some(if preferred == Some(path) {
                    path.to_owned()
                } else {
                    resolved
                }));
            }
        }
        anyhow::ensure!(
            !invalid,
            "No valid copy of {} passed weight verification. Restore the approved weights and retry. Existing files were left in place.",
            model.name
        );
        Ok(None)
    }
}

#[cfg(windows)]
fn platform() -> (&'static str, bool, bool) {
    ("Coordination only", false, false)
}
#[cfg(windows)]
pub(super) fn executable(_: &Path) -> bool {
    // Only for execution helpers. No supported local isolation backend.
    false
}
#[cfg(unix)]
pub(super) fn executable(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(target_os = "linux")]
fn platform() -> (&'static str, bool, bool) {
    use std::os::unix::fs::FileTypeExt;
    let service = Path::new("/run/kithrail-guest.sock")
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_socket());
    let kvm = Path::new("/dev/kvm")
        .metadata()
        .is_ok_and(|m| m.file_type().is_char_device());
    (
        "Firecracker",
        service && kvm && Path::new("/sys/fs/cgroup/cgroup.controllers").is_file(),
        executable(Path::new("/usr/bin/bwrap")),
    )
}
#[cfg(target_os = "macos")]
fn platform() -> (&'static str, bool, bool) {
    (
        "Apple Virtualization",
        cfg!(target_arch = "aarch64")
            && Path::new("/System/Library/Frameworks/Virtualization.framework").is_dir(),
        executable(Path::new("/usr/bin/sandbox-exec")),
    )
}

/// A cheap prerequisite for volunteering work. Check each scheduling pass
/// so a stopped Linux guest service can come back without a daemon restart.
/// Boot still validates all hashes and the private authenticated channel.
pub(super) fn guest_issue(vm: &Config) -> Option<String> {
    let (_, host, _) = platform();
    guest_issue_for(vm, host).or_else(||match host_limits(){
        Ok(caps)=>caps.and_then(|max| max.issue(&vm.limits)),
        Err(_)=>Some("Unable to read the Linux host limits. Ask the host administrator to check the guest installation.".into()),
    })
}

fn guest_issue_for(vm: &Config, host: bool) -> Option<String> {
    if !host {
        return Some(if cfg!(windows) {
            "This Windows node coordinates work. Connect a Linux or Apple Silicon peer for isolated tasks and inference."
        }else if cfg!(target_os="linux"){
            "Private guests are unavailable. Check KVM, cgroups v2 and the Kithrail guest service socket."
        }else {
            "Private guests are unavailable. Check Apple Silicon and the Virtualization framework."
        }.into());
    }
    if !executable(&vm.helper) {
        return Some("The private guest helper is missing or cannot run.".into());
    }
    vm.check_image(false)
        .err()
        .map(|e| format!("Guest image unavailable. {e}"))
}

fn available(path: &Path) -> Option<u64> {
    // A new profile or guest directory may not exist yet. Check the volume
    // that will host it without creating any directories.
    let root = path.ancestors().find(|p| p.exists())?;
    if root.is_symlink() || !root.is_dir() {
        return None;
    }
    free_mib(root).ok()
}

pub async fn inspect_installation(
    home: &Path,
    configured: Option<Config>,
    limits: &Limits,
    verify: bool,
) -> Result<Value> {
    let paths = PackagePaths::current(home)?;
    let vm = configured.unwrap_or_else(|| paths.guest(limits));
    let (backend, host, sandbox) = platform();
    let (cursor_adapter, node) =
        kithrail_providers::Endpoint::cursor_files(&home.join("adapters/cursor"));
    let guest_exec = executable(&vm.helper);
    let worker = executable(&paths.bin.join("kithrail-model"));
    let min = u64::from(vm.limits.min_free_mib) + u64::from(vm.limits.disk_mib);
    let free = available(&vm.scratch);
    let tools = vm.inventory();
    let image = tokio::task::spawn_blocking(move || vm.check_image(verify)).await?;
    let mut weights = vec![];
    for model in catalog()? {
        let path = paths.weights(&model);
        let state = if verify {
            match paths.verified_weights(&model, None).await {
                Ok(Some(_)) => "verified",
                Ok(None) => "missing",
                Err(_) => "invalid",
            }
        } else if weight_present(&path, &model) {
            "present"
        } else if paths
            .locations(&model)
            .1
            .is_some_and(|p| p.symlink_metadata().is_ok())
            || !matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        {
            "invalid"
        } else {
            "missing"
        };
        weights.push(json!({"name":model.name,"bytes":model.bytes,"state":state}));
    }
    Ok(json!({
        "version":env!("CARGO_PKG_VERSION"),"platform":std::env::consts::OS,"arch":std::env::consts::ARCH,
        "linux_worker":WorkerArchive::locate(&paths.resources).ok().map(|(kit,_)|kit),
        "verify":verify,"hypervisor":backend,"host_limits":host_limits().ok().flatten(),"host_present":host,"vm_helper":guest_exec,"image_present":image.is_ok(),
        "image_error":image.err().map(|e|format!("{e:#}")),"guest_tools":tools,"disk_free_mib":free,"disk_required_mib":min,
        "model_backend":paths.backend(),"model_worker":worker,"sandbox":sandbox,"models":weights,
        "provider_files":{"codex_cli":super::providers::codex_binary().is_ok(),
            "cursor_adapter":cursor_adapter,"node":node,"claude_messages":true},
    }))
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerArchive {
    sha256: String,
    bytes: u64,
}

impl WorkerArchive {
    fn locate(resources: &Path) -> Result<(Self, PathBuf)> {
        let path = resources.join("linux-worker.tar.gz");
        let index = resources.join("linux-worker.json");
        let md = index.symlink_metadata()?;
        anyhow::ensure!(
            md.is_file() && md.len() < 1024,
            "invalid worker archive manifest"
        );
        let archive: Self = serde_json::from_slice(&std::fs::read(index)?)?;
        let payload = path.symlink_metadata()?;
        anyhow::ensure!(
            kithrail_core::valid_hash(&archive.sha256)
                && payload.is_file()
                && archive.bytes > 0
                && archive.bytes == payload.len(),
            "incorrect worker archive"
        );
        Ok((archive, path))
    }
    fn export(resources: &Path, destination: &Path) -> Result<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::OpenOptionsExt;
        anyhow::ensure!(
            destination.is_absolute()
                && destination
                    .to_str()
                    .is_some_and(|name| name.ends_with(".tar.gz")),
            "choose a new .tar.gz file"
        );
        anyhow::ensure!(!destination.try_exists()?, "choose a new filename");
        let (archive, path) = Self::locate(resources)?;
        let dir = destination.parent().context("missing destination folder")?;
        let mut target = tempfile::Builder::new()
            .prefix(".kithrail-kit-")
            .tempfile_in(dir)?;
        let mut options = std::fs::OpenOptions::new();
        #[cfg(unix)]
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(kithrail_windows::NO_FOLLOW);
        }
        let mut input = options.read(true).open(path)?;
        anyhow::ensure!(input.metadata()?.is_file(), "worker kit not found");
        let bytes = std::io::copy(&mut input, &mut target)?;
        target.as_file().sync_all()?;
        anyhow::ensure!(
            bytes == archive.bytes
                && kithrail_isolation::hash_path(target.path())? == archive.sha256,
            "incorrect transfer kit hash"
        );
        target.persist_noclobber(destination)?;
        Ok(archive)
    }
}

/// The only input is an output path. Always read the application bundle
/// next to the current executable. This command never opens a node profile.
pub fn export_worker(destination: &Path) -> Result<Value> {
    let resources = PackagePaths::current(Path::new("/"))?.resources;
    Ok(serde_json::to_value(WorkerArchive::export(
        &resources,
        destination,
    )?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample(home: &Path) -> Result<(PackagePaths, Model)> {
        let paths = PackagePaths {
            bin: home.join("bin"),
            resources: home.join("resources"),
            home: home.to_owned(),
        };
        fs::create_dir_all(home.join("models"))?;
        fs::create_dir_all(paths.resources.join("models"))?;
        let mut model = catalog()?.remove(0);
        model.bytes = b"GGUFapproved".len() as u64;
        model.sha256 = "64d01cca1abb2e152ef1d8e372e4c3a1c3e3ba6899ee7a3742c7e8efe3a95ee4".into();
        Ok((paths, model))
    }

    #[tokio::test]
    async fn stale_worker_can_use_only_another_verified_copy_of_the_same_weights() -> Result<()> {
        let home = tempfile::tempdir()?;
        let (paths, model) = sample(home.path())?;
        let (cache, bundle) = paths.locations(&model);
        let bundle = bundle.unwrap();
        let preferred = home.path().join("approved.gguf");
        assert_eq!(paths.verified_weights(&model, None).await?, None);
        fs::write(&cache, b"GGUF")?;
        assert!(!weight_present(&cache, &model));
        assert!(paths.verified_weights(&model, Some(&cache)).await.is_err());
        fs::write(&bundle, b"GGUFapproved")?;
        assert_eq!(paths.weights(&model), bundle);
        assert_eq!(
            paths.verified_weights(&model, Some(&cache)).await?,
            Some(bundle.canonicalize()?)
        );
        assert_eq!(fs::read(&cache)?, b"GGUF");
        // Size checks are only a hint. Equal-length replacements still
        // need a full hash before the existing worker can use a copy.
        fs::write(&cache, b"GGUFmodified")?;
        assert!(weight_present(&cache, &model));
        assert_eq!(
            paths.verified_weights(&model, Some(&cache)).await?,
            Some(bundle.canonicalize()?)
        );
        assert_eq!(fs::read(&cache)?, b"GGUFmodified");
        fs::write(&bundle, b"GGUFmodified")?;
        assert!(paths.verified_weights(&model, Some(&cache)).await.is_err());
        fs::write(&cache, b"GGUFapproved")?;
        fs::write(&preferred, b"GGUFapproved")?;
        assert_eq!(
            paths.verified_weights(&model, Some(&preferred)).await?,
            Some(preferred.clone())
        );
        fs::remove_file(&preferred)?;
        assert_eq!(
            paths.verified_weights(&model, Some(&preferred)).await?,
            Some(cache.canonicalize()?)
        );
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&cache, &preferred)?;
            assert!(!weight_present(&preferred, &model));
            assert_eq!(
                paths.verified_weights(&model, Some(&preferred)).await?,
                Some(cache.canonicalize()?)
            );
            assert!(preferred.is_symlink());
        }
        Ok(())
    }

    #[tokio::test]
    async fn imported_models_never_switch_to_a_package_or_external_binding() -> Result<()> {
        let home = tempfile::tempdir()?;
        let (paths, mut model) = sample(home.path())?;
        let (cache, bundle) = paths.locations(&model);
        let bundle = bundle.unwrap();
        fs::write(&bundle, b"GGUFapproved")?;
        for origin in ["ollama:", "hub:"] {
            model.source = format!("{origin}{}", model.sha256);
            assert_eq!(paths.weights(&model), cache);
            assert_eq!(paths.verified_weights(&model, Some(&bundle)).await?, None);
            fs::write(&cache, b"GGUFmodified")?;
            assert!(paths.verified_weights(&model, Some(&bundle)).await.is_err());
            fs::remove_file(&cache)?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn software_inventory_needs_no_login_or_profile() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path().join("unused");
        let report = inspect_installation(&home, None, &Limits::default(), false).await?;
        let tools = &report["provider_files"];
        assert!(tools["codex_cli"].is_boolean() && tools["node"].is_boolean());
        assert_eq!(tools["cursor_adapter"], false);
        assert_eq!(tools["claude_messages"], true);
        assert!(!home.exists());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn guest_availability_follows_the_host_and_manifest() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let cfg = Config {
            helper: root.join("helper"),
            scratch: root.to_owned(),
            image: root.to_owned(),
            limits: Limits::default(),
            diagnostics: false,
        };
        assert!(
            guest_issue_for(&cfg, false)
                .unwrap()
                .contains("Private guests")
        );
        assert!(guest_issue_for(&cfg, true).unwrap().contains("helper"));
        std::fs::write(&cfg.helper, b"not executed")?;
        std::fs::set_permissions(&cfg.helper, std::fs::Permissions::from_mode(0o700))?;
        assert!(guest_issue_for(&cfg, true).unwrap().contains("Guest image"));
        for name in ["kernel", "initramfs.gz"] {
            std::fs::write(root.join(name), b"not booted")?;
        }
        let manifest = json!({"version":1,"arch":std::env::consts::ARCH,"kernel_sha256":"a".repeat(64),"initrd_sha256":"b".repeat(64)});
        std::fs::write(root.join("image.json"), serde_json::to_vec(&manifest)?)?;
        assert!(guest_issue_for(&cfg, true).is_none());
        assert!(cfg.check_image(true).is_err());
        assert!(guest_issue_for(&cfg, false).is_some());
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn an_executable_does_not_enable_windows_guests() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cfg = Config {
            helper: std::env::current_exe()?,
            scratch: dir.path().into(),
            image: dir.path().into(),
            limits: Limits::default(),
            diagnostics: false,
        };
        assert!(guest_issue(&cfg).unwrap().contains("coordinates work"));
        Ok(())
    }

    #[test]
    fn export_only_the_bundled_bytes_once() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let resources = folder.path();
        let source = resources.join("linux-worker.tar.gz");
        let output = resources.join("output.tar.gz");
        fs::write(&source, b"kit")?;
        let digest = kithrail_isolation::hash_path(&source)?;
        fs::write(
            resources.join("linux-worker.json"),
            json!({"sha256":digest,"bytes":3}).to_string(),
        )?;
        assert_eq!(WorkerArchive::export(resources, &output)?.sha256, digest);
        assert!(WorkerArchive::export(resources, &output).is_err());
        fs::write(&source, b"bad")?;
        let next = resources.join("new.tar.gz");
        assert!(WorkerArchive::export(resources, &next).is_err());
        assert!(!next.exists());
        fs::remove_file(&source)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&output, &source)?;
            assert!(WorkerArchive::export(resources, &next).is_err());
        }
        assert_eq!(fs::read(output)?, b"kit");
        Ok(())
    }
}

//! Parse the exact lockfiles selected by this node's operator. Paths and
//! registry URLs supplied by dependency manifests never drive host I/O.
use super::*;

const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";
const MAX_LOCK: u64 = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub name: String,
    pub version: String,
    pub checksum: Id,
}

impl Package {
    /// Only the canonical sparse index origin is used. Construct the
    /// relative path after validating every interpolated URL component.
    pub fn index_path(&self) -> Result<String> {
        ensure!(
            !self.name.is_empty()
                && self.name.len() <= 64
                && self
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
            "invalid crates.io package name"
        );
        ensure!(
            valid_hash(&self.checksum)
                && self.version.len() <= 96
                && semver::Version::parse(&self.version)
                    .is_ok_and(|v| v.to_string() == self.version),
            "invalid registry checksum or version"
        );
        let s = self.name.to_ascii_lowercase();
        Ok(match s.len() {
            1 | 2 => format!("{}/{s}", s.len()),
            3 => format!("3/{}/{s}", &s[..1]),
            _ => format!("{}/{}/{s}", &s[..2], &s[2..4]),
        })
    }
    pub fn filename(&self) -> Result<String> {
        self.index_path()?;
        Ok(format!("{}-{}.crate", self.name, self.version))
    }
    pub fn verify_metadata(&self, metadata: &[u8]) -> Result<()> {
        ensure!(
            !metadata.contains(&b'\n') && metadata.len() <= 1024 * 1024,
            "unexpected registry record"
        );
        let row: serde_json::Value = serde_json::from_slice(metadata)?;
        ensure!(
            row["name"] == self.name
                && row["vers"] == self.version
                && row["cksum"] == self.checksum
                && row["yanked"] == false
                && row["deps"].is_array()
                && row["features"].is_object(),
            "missing, withdrawn or mismatched registry package"
        );
        ensure!(
            row["deps"]
                .as_array()
                .unwrap()
                .iter()
                .all(|d| d["registry"].is_null()),
            "private registries require a separately prepared image"
        );
        Ok(())
    }
}

#[derive(Deserialize)]
struct Lock {
    version: u32,
    package: Vec<Entry>,
}
#[derive(Deserialize)]
struct Entry {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    #[serde(default)]
    dependencies: Vec<String>,
}

impl Lock {
    /// Resolve only edges already pinned in the v3/v4 lock. Never invoke
    /// Cargo on the host or guess a version for an ambiguous name.
    fn reachable(&self, roots: &[String]) -> Result<BTreeSet<usize>> {
        use std::collections::BTreeMap;

        ensure!(
            (1..=32).contains(&roots.len()),
            "invalid Cargo root selection"
        );
        let mut local = BTreeMap::new();
        let mut versions = BTreeMap::new();
        let mut names = BTreeMap::new();
        for (i, package) in self.package.iter().enumerate() {
            let name = package.name.as_str();
            let version = package.version.as_str();
            ensure!(
                versions.insert((name, version), i).is_none(),
                "ambiguous Cargo package version"
            );
            names
                .entry(name)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(i));
            if package.source.is_none() {
                ensure!(
                    local.insert(name, i).is_none(),
                    "duplicate local Cargo package name"
                );
            }
        }

        let mut pending = Vec::new();
        let mut seen = BTreeSet::new();
        for root in roots {
            let i = *local
                .get(root.as_str())
                .context("Cargo root is not a local package in this lockfile")?;
            ensure!(seen.insert(i), "duplicate Cargo root");
            pending.push(i);
        }
        while let Some(i) = pending.pop() {
            for edge in &self.package[i].dependencies {
                let next = match edge.split_once(' ') {
                    Some((name, version)) => versions.get(&(name, version)).copied(),
                    None => names.get(edge.as_str()).copied().flatten(),
                }
                .context("missing or ambiguous dependency in selected Cargo packages")?;
                if seen.insert(next) {
                    pending.push(next);
                }
            }
        }
        Ok(seen)
    }
}

fn parse(source: &[u8], roots: Option<&[String]>) -> Result<Vec<Package>> {
    ensure!(
        source.len() <= MAX_LOCK as usize,
        "oversized Cargo lockfile"
    );
    let lock: Lock = toml::from_str(std::str::from_utf8(source)?)
        .map_err(|_| anyhow::anyhow!("invalid Cargo.lock"))?;
    ensure!(
        (3..=4).contains(&lock.version) && lock.package.len() <= 5000,
        "use a version 3 or 4 lockfile with at most 5,000 packages"
    );
    let selected = roots.map(|r| lock.reachable(r)).transpose()?;
    let mut values = vec![];
    for (i, entry) in lock.package.into_iter().enumerate() {
        let Some(registry) = entry.source else {
            continue;
        };
        ensure!(
            registry == CRATES_IO,
            "Git or private dependencies need a custom offline image"
        );
        let package = Package {
            name: entry.name,
            version: entry.version,
            checksum: entry.checksum.context("missing package checksum")?,
        };
        package.index_path()?;
        if selected.as_ref().is_none_or(|ids| ids.contains(&i)) {
            values.push(package);
        }
    }
    Ok(values)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CargoPlan {
    pub locks: Map<Id>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub roots: Map<Vec<String>>,
    pub packages: Vec<Package>,
}

impl Tree {
    pub fn cargo_locks(&self) -> Vec<Id> {
        self.files
            .keys()
            .filter(|path| path.ends_with("/Cargo.lock"))
            .cloned()
            .collect()
    }
    pub async fn cargo_plan(&self, locks: &[Id]) -> Result<CargoPlan> {
        ensure!(
            (1..=32).contains(&locks.len()),
            "select 1 to 32 approved Cargo.lock files"
        );
        ensure!(
            self.spec
                .cargo_roots
                .keys()
                .all(|path| locks.contains(path)),
            "select every Cargo.lock with required workspace packages"
        );
        let mut receipts = Map::new();
        let mut roots = Map::new();
        let mut pinned = Map::<Package>::new();
        let mut reader = self.reader();
        let mut remaining = 8 * MAX_LOCK;
        for path in locks {
            let file = self
                .files
                .get(path)
                .context("lockfile is outside the authorized snapshot")?;
            ensure!(
                path.ends_with("/Cargo.lock")
                    && file.size <= MAX_LOCK
                    && file.size <= remaining
                    && receipts.insert(path.clone(), file.oid.clone()).is_none(),
                "invalid, duplicate or excessive lockfiles"
            );
            remaining -= file.size;
            let selection = self.spec.cargo_roots.get(path);
            if let Some(names) = selection {
                roots.insert(path.clone(), names.clone());
            }
            for item in parse(&reader.read(path).await?, selection.map(Vec::as_slice))? {
                let key = item.filename()?.to_ascii_lowercase();
                if let Some(previous) = pinned.get(&key) {
                    ensure!(*previous == item, "conflicting lockfile checksums");
                } else {
                    pinned.insert(key, item);
                }
                ensure!(
                    pinned.len() <= 4096,
                    "too many packages for a dependency layer"
                );
            }
        }
        ensure!(
            roots.is_empty() || !pinned.is_empty(),
            "selected workspace packages have no registry dependencies. Remove cargo_roots from the specification before using the built-in toolchain"
        );
        Ok(CargoPlan {
            locks: receipts,
            roots,
            packages: pinned.into_values().collect(),
        })
    }
}

impl CargoPlan {
    pub fn applicable(&self, tree: &Tree) -> bool {
        !self.locks.is_empty()
            && self.roots == tree.spec.cargo_roots
            && self.roots.keys().all(|path| self.locks.contains_key(path))
            && self
                .locks
                .iter()
                .all(|(path, hash)| tree.files.get(path).is_some_and(|f| &f.oid == hash))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_and_unpinned_cargo_edges_cannot_expand_a_selection() -> Result<()> {
        let source = format!(
            r#"
version=3
[[package]]
name="root"
version="0.1.0"
dependencies=["sub", "dep 1.0.0"]
[[package]]
name="sub"
version="0.1.0"
dependencies=["root"]
[[package]]
name="dep"
version="1.0.0"
source="{CRATES_IO}"
checksum="{}"
[[package]]
name="dep"
version="2.0.0"
source="{CRATES_IO}"
checksum="{}"
"#,
            "a".repeat(64),
            "b".repeat(64)
        );
        let selected = |raw: &str| parse(raw.as_bytes(), Some(&["root".into()]));
        let packages = selected(&source)?;
        assert_eq!(packages.len(), 1);
        assert_eq!(packages[0].version, "1.0.0");
        for edge in [
            "dep",
            "dep 3.0.0",
            "unknown",
            "dep 1.0.0 (other)",
            "dep 1.0.0 extra",
        ] {
            assert!(
                selected(&source.replace("dep 1.0.0", edge)).is_err(),
                "{edge}"
            );
        }
        assert!(selected(&source.replace("2.0.0", "1.0.0")).is_err());
        assert!(selected(&source.replace(CRATES_IO, "git+https://example.invalid")).is_err());
        assert!(selected(&source.replace(&"b".repeat(64), "short")).is_err());
        Ok(())
    }

    #[test]
    fn registry_paths_never_use_supplied_origins_or_traversals() -> Result<()> {
        let text = format!(
            "version = 4\n[[package]]\nname='own'\nversion='0.1.0'\n[[package]]\nname='itoa'\nversion='1.0.19'\nsource='{CRATES_IO}'\nchecksum='{}'\n",
            "a".repeat(64)
        );
        let packages = parse(text.as_bytes(), None)?;
        assert_eq!(packages.len(), 1);
        let mut p = packages[0].clone();
        for (name, expected) in [
            ("itoa", "it/oa/itoa"),
            ("B", "1/b"),
            ("Ui", "2/ui"),
            ("tok", "3/t/tok"),
        ] {
            p.name = name.into();
            assert_eq!(p.index_path()?, expected);
        }
        for item in [
            text.replace("itoa", "../net"),
            text.replace("1.0.19", "1.0.19?x=1"),
            text.replace(CRATES_IO, "git+https://example.invalid/"),
            text.replace("itoa", "bad.org"),
            text.replace(&"a".repeat(64), "short"),
        ] {
            assert!(parse(item.as_bytes(), None).is_err());
        }
        Ok(())
    }
}

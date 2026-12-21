//! The package cache is device-local. A layer points to approved immutable
//! archives. Preparing another layer must never evict a project's active one.
use super::*;
use sha2::{Digest, Sha256};

fn key(project: &str) -> String {
    format!("cargo-layer/{project}")
}
fn prune(conn: &Connection) -> Result<usize> {
    Ok(conn.execute("DELETE FROM packages WHERE NOT EXISTS (SELECT 1 FROM package_refs r WHERE r.checksum=packages.checksum)",[])?)
}

impl Store {
    pub fn cargo_layer<T: DeserializeOwned>(&self, project: &str) -> Result<Option<T>> {
        self.local(&key(project))
    }
    pub fn package_size(&self, hash: &str) -> Result<Option<u64>> {
        Ok(self
            .db()?
            .query_row(
                "SELECT length(archive)+length(metadata) FROM packages WHERE checksum=?1",
                [hash],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(u64::try_from)
            .transpose()?)
    }
    pub fn package_usage(&self) -> Result<u64> {
        Ok(self
            .db()?
            .query_row(
                "SELECT COALESCE(SUM(length(archive)+length(metadata)),0) FROM packages",
                [],
                |r| r.get::<_, i64>(0),
            )?
            .try_into()?)
    }
    pub fn package(&self, hash: &str) -> Result<(Vec<u8>, Vec<u8>)> {
        let (index, body): (Vec<u8>, Vec<u8>) = self.db()?.query_row(
            "SELECT metadata,archive FROM packages WHERE checksum=?1",
            [hash],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            hex::encode(Sha256::digest(&body)) == hash,
            "dependency checksum mismatch"
        );
        Ok((index, body))
    }
    pub fn cache_package(&self, hash: &str, index: &[u8], body: &[u8]) -> Result<()> {
        ensure!(
            valid_hash(hash)
                && (1..=1024 * 1024).contains(&index.len())
                && (1..=64 * 1024 * 1024).contains(&body.len())
                && hex::encode(Sha256::digest(body)) == hash,
            "invalid registry archive or checksum"
        );
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM packages WHERE checksum=?1)",
            [hash],
            |row| row.get::<_, bool>(0),
        )? {
            ensure!(
                objects::used(&tx)?.saturating_add((body.len() + index.len()) as u64)
                    <= self.limit.load(Ordering::Acquire),
                "encrypted cache is full"
            );
            self.check_disk(body.len().saturating_add(index.len()))?;
            tx.execute(
                "INSERT INTO packages(checksum,metadata,archive) VALUES(?1,?2,?3)",
                params![hash, index, body],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
    pub fn install_layer<T: Serialize>(
        &self,
        project: &str,
        layer: Option<&T>,
        hashes: &BTreeSet<Id>,
    ) -> Result<()> {
        ensure!(
            layer.is_some() != hashes.is_empty(),
            "an approved layer must reference its packages"
        );
        let mut db = self.db()?;
        let tx = db.transaction()?;
        tx.execute("DELETE FROM package_refs WHERE project=?1", [project])?;
        if let Some(manifest) = layer {
            let value = bytes(manifest)?;
            ensure!(value.len() <= 2 * 1024 * 1024, "oversized package manifest");
            for id in hashes {
                tx.execute(
                    "INSERT INTO package_refs(project,checksum) VALUES(?1,?2)",
                    params![project, id],
                )?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO local(id,data) VALUES (?1,?2)",
                params![key(project), value],
            )?;
        } else {
            tx.execute("DELETE FROM local WHERE id=?1", [key(project)])?;
        }
        prune(&tx)?;
        tx.commit()?;
        Ok(())
    }
    pub fn clear_unreferenced_packages(&self) -> Result<usize> {
        let db = self.db()?;
        prune(&db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_local_references_keep_verified_archives() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path().join("db"), Identity::generate())?;
        let a = db.create(ProjectSpec::observe("One", "Housekeeping"))?;
        let b = db.create(ProjectSpec::observe("Two", "Housekeeping"))?;
        let hash = hex::encode(Sha256::digest(b"crate"));
        let entries = BTreeSet::from([hash.clone()]);
        db.set_cache_limit(6);
        ensure!(db.cache_package(&hash, b"{}", b"crate").is_err(), "quota");
        db.set_cache_limit(7);
        db.set_disk_floor(u32::MAX);
        ensure!(
            db.cache_package(&hash, b"{}", b"crate").is_err(),
            "disk reserve"
        );
        assert_eq!(db.package_usage()?, 0);
        db.set_disk_floor(0);
        ensure!(db.cache_package(&hash, b"{}", b"other").is_err(), "digest");
        db.cache_package(&hash, b"{}", b"crate")?;
        db.install_layer(&a, Some(&"v1"), &entries)?;
        db.cache_package(&hash, b"{}", b"crate")?;
        db.install_layer(&b, Some(&"v1"), &entries)?;
        assert_eq!(db.cache_usage()?, 7);
        assert!(db.advertised_objects(&a)?.is_empty());
        assert!(
            db.install_layer(
                &a,
                Some(&"missing"),
                &BTreeSet::from(["missing".to_owned()])
            )
            .is_err()
        );
        assert_eq!(db.cargo_layer::<String>(&a)?.unwrap(), "v1");
        db.install_layer::<String>(&a, None, &BTreeSet::new())?;
        assert_eq!(db.package(&hash)?.1, b"crate");
        db.install_layer::<String>(&b, None, &BTreeSet::new())?;
        assert_eq!(db.cache_usage()?, 0);
        assert!(db.package_size(&hash)?.is_none());
        Ok(())
    }
}

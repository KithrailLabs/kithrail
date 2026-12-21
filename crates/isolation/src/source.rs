//! A guest may ask only for a fixed-size block of a numbered, pinned object.
//! The host never interprets a guest path, follows a link or mounts a disk.
use super::*;
use kithrail_project::{Reader, Tree};
use kithrail_protocol::{SOURCE_BATCH, SOURCE_BLOCK, SOURCE_FILES, SourceFile};
use std::collections::BTreeSet;

pub(super) struct Source {
    inputs: Vec<SourceFile>,
    reader: Reader<'static>,
    loaded: Option<(u32, Vec<u8>)>,
    requested: BTreeSet<u32>,
    transferred: u64,
}
impl Source {
    pub(super) async fn fetch(
        &mut self,
        file: u32,
        offset: u64,
        meter: &mut TransferMeter,
    ) -> Result<Request> {
        let input = self
            .inputs
            .get(file as usize)
            .context("unauthorized source number")?;
        ensure!(
            offset < input.size && offset.is_multiple_of(SOURCE_BLOCK as u64),
            "invalid source range"
        );
        let size = (input.size - offset).min(SOURCE_BLOCK as u64);
        ensure!(
            size <= meter.remaining(),
            "source reads exceeded the guest transfer allowance"
        );
        if self.loaded.as_ref().is_none_or(|(id, _)| *id != file) {
            self.loaded = None;
            let data = self.reader.read(&input.path).await?;
            ensure!(
                data.len() as u64 == input.size,
                "pinned source length changed"
            );
            self.loaded = Some((file, data));
        }
        self.requested.insert(file);
        self.transferred += size;
        meter.charge(size, Some(self.requested.len()))?;
        // Long emulated fixtures may spend hours checking managed exports.
        // Report aggregate progress without printing paths or project data.
        #[cfg(test)]
        if self.transferred % (256 * 1048576) < size {
            println!(
                "Pinned source transfer reached {} MiB across {} files",
                self.transferred / 1048576,
                self.requested.len()
            );
        }
        let block = &self.loaded.as_ref().unwrap().1[offset as usize..(offset + size) as usize];
        Ok(Request::SourceBlock { data: b64(block) })
    }
}

impl Session {
    pub fn source_stats(&self) -> Option<(usize, u64)> {
        self.source
            .as_ref()
            .map(|s| (s.requested.len(), s.transferred))
    }
    pub(super) async fn expose(&mut self, tree: &Tree) -> Result<()> {
        ensure!(
            self.source.is_none() && !tree.files.is_empty() && tree.files.len() <= SOURCE_FILES,
            "invalid source snapshot"
        );
        let mut inputs = Vec::with_capacity(tree.files.len());
        for (path, file) in &tree.files {
            ensure!(
                relative(path)
                    && file.destination() == *path
                    && !path.starts_with(".")
                    && file.size <= kithrail_project::MAX_FILE,
                "invalid source input"
            );
            inputs.push(SourceFile {
                path: path.clone(),
                size: file.size,
                executable: file.executable,
            });
        }
        for (i, batch) in inputs.chunks(SOURCE_BATCH).enumerate() {
            let start = i * SOURCE_BATCH;
            let req = Request::Sources {
                start: start as u32,
                files: batch.to_vec(),
                last: start + batch.len() == inputs.len(),
            };
            ensure!(
                matches!(self.send(req).await?, Reply::Ok),
                "private source manifest refused"
            );
        }
        self.source = Some(Source {
            reader: tree.owned_reader(),
            inputs,
            loaded: None,
            requested: BTreeSet::new(),
            transferred: 0,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kithrail_core::{Map, Repository, digest};
    use kithrail_project::{Archive, Entry, File, blob_hash};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    #[tokio::test]
    async fn source_requests_are_pinned_to_one_manifest_and_debit_every_block() -> Result<()> {
        let mut spec = ProjectSpec::observe("Rail", "Source files");
        spec.repos.push(Repository {
            name: "demo".into(),
            remote: "test/demo".into(),
            branch: "main".into(),
            inputs: vec!["src".into()],
            revision: "a".repeat(40),
            writable: vec!["src".into()],
            generated: vec![],
            excluded: vec![],
        });
        let data = vec![42; SOURCE_BLOCK + 17];
        let file = File {
            repo: "demo".into(),
            path: "src/map".into(),
            executable: false,
            oid: blob_hash(&data),
            size: data.len() as u64,
        };
        let input = SourceFile {
            path: file.destination(),
            size: file.size,
            executable: false,
        };
        let id = blake3::hash(&data).to_hex().to_string();
        let index = Map::from([(
            file.destination(),
            Entry {
                file,
                chunk: id.clone(),
                offset: 0,
            },
        )]);
        let archive = Archive {
            version: 1,
            spec: digest(&spec),
            index,
        };
        let reads = Arc::new(AtomicUsize::new(0));
        let count = reads.clone();
        let bytes = data.clone();
        let tree = Tree::restore(
            &spec,
            archive.clone(),
            Arc::new(move |key| {
                ensure!(key == id, "wrong chunk");
                count.fetch_add(1, Ordering::Relaxed);
                Ok(bytes.clone())
            }),
            1048576,
        )?;
        let mut source = Source {
            reader: tree.owned_reader(),
            inputs: vec![input],
            requested: BTreeSet::new(),
            loaded: None,
            transferred: 0,
        };
        let mut meter = TransferMeter::new(data.len() as u64);
        let monitor = meter.clone();
        for (file, offset) in [(50, 0), (0, 1), (0, u64::MAX), (0, 2 * SOURCE_BLOCK as u64)] {
            assert!(source.fetch(file, offset, &mut meter).await.is_err());
        }
        assert_eq!(reads.load(Ordering::Relaxed), 0);
        assert_eq!(meter.remaining(), data.len() as u64);
        let last = source.fetch(0, SOURCE_BLOCK as u64, &mut meter).await?;
        assert!(matches!(last,Request::SourceBlock{data} if unb64(&data)?==[42;17]));
        assert_eq!(meter.remaining(), SOURCE_BLOCK as u64);
        let _ = source.fetch(0, 0, &mut meter).await?;
        assert_eq!(meter.remaining(), 0);
        assert_eq!(monitor.status().source_files, 1);
        assert_eq!(monitor.status().source_bytes, data.len() as u64);
        assert!(source.fetch(0, 0, &mut meter).await.is_err());
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        let corrupted = Tree::restore(
            &spec,
            archive,
            Arc::new(|_| Ok(vec![0; SOURCE_BLOCK + 17])),
            1048576,
        )?;
        source.reader = corrupted.owned_reader();
        source.loaded = None;
        meter = TransferMeter::new(SOURCE_BLOCK as u64);
        assert!(source.fetch(0, 0, &mut meter).await.is_err());
        Ok(())
    }
}

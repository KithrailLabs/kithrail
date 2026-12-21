use super::*;
/// Small files share a content-addressed chunk. Large files are isolated to
/// avoid re-transmitting unrelated artwork after a source-only change.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub file: File,
    pub chunk: Id,
    pub offset: u64,
}
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    pub version: u16,
    pub spec: Id,
    pub index: Map<Entry>,
}
impl Archive {
    pub fn chunks(&self) -> BTreeSet<Id> {
        self.index.values().map(|r| r.chunk.clone()).collect()
    }
}
impl Tree {
    pub async fn archive(&self, mut put: impl FnMut(&[u8]) -> Result<Id>) -> Result<Archive> {
        let mut reader = self.reader();
        let mut block = Vec::new();
        let mut index = Map::new();
        let mut entries: Vec<Entry> = vec![];
        let flush = |block: &mut Vec<u8>,
                     entries: &mut Vec<Entry>,
                     index: &mut Map<Entry>,
                     put: &mut dyn FnMut(&[u8]) -> Result<Id>|
         -> Result<()> {
            if !entries.is_empty() {
                let id = put(block)?;
                ensure!(
                    id == blake3::hash(block).to_hex().as_str(),
                    "object store returned wrong digest"
                );
                for mut e in entries.drain(..) {
                    e.chunk = id.clone();
                    index.insert(e.file.destination(), e);
                }
                block.clear();
            }
            Ok(())
        };
        for (k, file) in &self.files {
            if block.len() + file.size as usize > 8 * 1024 * 1024 {
                flush(&mut block, &mut entries, &mut index, &mut put)?;
            }
            entries.push(Entry {
                file: file.clone(),
                chunk: String::new(),
                offset: block.len() as u64,
            });
            block.extend(reader.read(k).await?);
        }
        flush(&mut block, &mut entries, &mut index, &mut put)?;
        Ok(Archive {
            version: 1,
            spec: digest(&self.spec),
            index,
        })
    }
}

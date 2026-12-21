//! Read only the Hub fields needed for provenance and a standalone GGUF.
//! No repository tree walkers, relative paths, URLs from cards or tag aliases.
use super::*;

#[derive(Deserialize)]
pub(super) struct Entry {
    pub id: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    pipeline_tag: Option<String>,
}
impl Entry {
    pub fn eligible(
        &self,
        owner: &str,
        publishers: &BTreeSet<String>,
        allowed: &ModelLicenses,
    ) -> bool {
        !self.private
            && approved(&self.id, publishers)
            && self
                .id
                .split_once('/')
                .is_some_and(|(actual, _)| actual == owner)
            && self
                .pipeline_tag
                .as_deref()
                .is_none_or(|v| v == "text-generation")
            && self.tags.iter().any(|v| v == "gguf")
            && self
                .tags
                .iter()
                .filter_map(|t| t.strip_prefix("license:"))
                .any(|id| ModelLicense::parse(id).is_ok_and(|id| allowed.0.contains(&id)))
    }
}

#[derive(Deserialize)]
struct Object {
    sha256: String,
    size: u64,
}
#[derive(Deserialize)]
struct File {
    rfilename: String,
    size: Option<u64>,
    lfs: Option<Object>,
}

#[derive(Deserialize)]
struct Data {
    license: String,
    license_link: Option<String>,
    license_name: Option<String>,
    #[serde(default)]
    base_model: Value,
}
#[derive(Deserialize)]
pub(super) struct Card {
    pub id: String,
    pub sha: String,
    gated: Value,
    private: bool,
    disabled: bool,
    tags: Vec<String>,
    pipeline_tag: Option<String>,
    siblings: Vec<File>,
    #[serde(rename = "cardData")]
    data: Data,
}

pub(super) struct Declaration {
    pub file: String,
    pub license: ModelLicense,
    bases: Vec<String>,
    size: u64,
}

impl Declaration {
    pub fn verify(self, card: &Card, bytes: Vec<u8>) -> Result<Terms> {
        ensure!(self.size == bytes.len() as u64, "License file changed");
        ensure!(
            license::recognize(&bytes)? == self.license,
            "The complete license text conflicts with the declared license"
        );
        Ok(Terms {
            repository: card.id.clone(),
            revision: card.sha.clone(),
            file: self.file,
            license: self.license,
            sha256: sha(&bytes),
            text: String::from_utf8(bytes)?,
            bases: self.bases,
        })
    }
}

fn controlled_file(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let leaf = lower.as_str();
    [
        "license",
        "licence",
        "copying",
        "notice",
        "terms",
        "use_policy",
        "acceptable_use",
        "copyright",
    ]
    .iter()
    .any(|key| leaf.contains(key))
}

impl Card {
    pub fn check(&self, repository: &str) -> Result<()> {
        ensure!(
            self.id == repository
                && pinned(&self.sha)
                && !self.disabled
                && !self.private
                && self.gated == false
                && self.siblings.len() <= 2048,
            "Expected an accessible public model at an exact revision"
        );
        let distinct: BTreeSet<_> = self
            .siblings
            .iter()
            .map(|s| s.rfilename.to_ascii_lowercase())
            .collect();
        ensure!(
            distinct.len() == self.siblings.len(),
            "Ambiguous filenames in the model repository"
        );
        Ok(())
    }
    pub fn declaration(&self, publishers: &BTreeSet<String>) -> Result<Declaration> {
        let license = ModelLicense::parse(&self.data.license)?;
        let labels: Vec<_> = self
            .tags
            .iter()
            .filter_map(|t| t.strip_prefix("license:"))
            .collect();
        ensure!(
            labels.len() == 1
                && ModelLicense::parse(labels[0])? == license
                && self
                    .data
                    .license_name
                    .as_ref()
                    .is_none_or(|name| ModelLicense::parse(name).ok() == Some(license)),
            "Conflicting or missing license declarations"
        );
        let mut legal = self
            .siblings
            .iter()
            .filter(|s| controlled_file(&s.rfilename));
        let terms = legal
            .next()
            .context("There is no complete license file in this revision")?;
        let file = &terms.rfilename;
        ensure!(
            legal.next().is_none()
                && matches!(
                    file.to_ascii_lowercase().as_str(),
                    "license" | "license.md" | "license.txt" | "licence" | "copying"
                )
                && terms.lfs.is_none(),
            "Additional or ambiguous licensing files require manual review"
        );
        if let Some(link) = &self.data.license_link {
            ensure!(
                ["main", &self.sha]
                    .into_iter()
                    .any(|rev| ["blob", "resolve"]
                        .into_iter()
                        .any(|part| link == &format!("{ORIGIN}/{}/{part}/{rev}/{file}", self.id))),
                "The card references different or external license terms"
            );
        }
        let size = terms
            .size
            .filter(|n| (1..=MAX_TERMS as u64).contains(n))
            .context("The license file is empty, oversized or unavailable")?;
        let raw = match &self.data.base_model {
            Value::String(name) => vec![name.clone()],
            Value::Array(list) => list
                .iter()
                .map(|name| {
                    name.as_str()
                        .map(str::to_owned)
                        .context("Ambiguous base-model declaration")
                })
                .collect::<Result<Vec<_>>>()?,
            Value::Null => Vec::new(),
            _ => bail!("Ambiguous base-model declaration"),
        };
        let bases: BTreeSet<_> = raw.iter().cloned().collect();
        ensure!(
            raw.len() == bases.len()
                && bases.len() < MAX_SOURCES
                && bases
                    .iter()
                    .all(|repo| approved(repo, publishers) && repo != &self.id),
            "A declared base model is ambiguous or outside the approved publishers"
        );
        let mut tagged = BTreeSet::new();
        for value in self
            .tags
            .iter()
            .filter_map(|tag| tag.strip_prefix("base_model:"))
        {
            let repo = value.rsplit(':').next().unwrap_or("");
            ensure!(
                bases.contains(repo),
                "The base-model tags and model card disagree"
            );
            tagged.insert(repo.to_owned());
        }
        ensure!(tagged == bases, "Incomplete base-model tags");
        Ok(Declaration {
            file: file.to_owned(),
            license,
            bases: raw,
            size,
        })
    }

    pub(super) fn retain_weight(&mut self, hash: &str) {
        self.siblings.retain(|s| {
            !s.rfilename.to_ascii_lowercase().ends_with(".gguf")
                || s.lfs.as_ref().is_some_and(|o| o.sha256 == hash)
        });
    }
    pub fn select(
        &self,
        max_bytes: u64,
        excluded: &BTreeSet<String>,
        pick: u64,
    ) -> Result<(String, String, u64)> {
        ensure!(
            self.pipeline_tag.as_deref() == Some("text-generation")
                && self.tags.iter().any(|s| s == "gguf")
                && !self
                    .tags
                    .iter()
                    .any(|s| matches!(s.as_str(), "custom_code" | "adapter" | "peft")),
            "Select a standalone GGUF text model"
        );
        // Quantizations must name at least one upstream source. A hub
        // license label cannot substitute for the source license chain.
        ensure!(
            !self.data.base_model.is_null()
                && !self.data.base_model.as_array().is_some_and(Vec::is_empty),
            "The quantization does not declare its base model"
        );
        let files: Vec<_> = self
            .siblings
            .iter()
            .filter_map(|s| {
                let n = &s.rfilename;
                let object = s.lfs.as_ref()?;
                let lowercase = n.to_ascii_lowercase();
                (component(n)
                    && lowercase.ends_with(".gguf")
                    && !["-of-", "mmproj", "adapter", "lora", "projector"]
                        .iter()
                        .any(|x| lowercase.contains(x))
                    && s.size == Some(object.size)
                    && ((1 << 20)..=max_bytes).contains(&object.size)
                    && valid_hash(&object.sha256)
                    && !excluded.contains(&object.sha256))
                .then_some((n, object))
            })
            .collect();
        ensure!(
            !files.is_empty(),
            "No new standalone GGUF with a known hash fits the current limits"
        );
        let (file, object) = files[(pick % files.len() as u64) as usize];
        Ok((file.clone(), object.sha256.clone(), object.size))
    }
}

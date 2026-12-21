use super::*;
/// Context is bounded in UTF-8 bytes, conservatively treated as one token
/// per byte. The caller reserves room for instructions and the response.
#[derive(Default, Debug, Serialize, Deserialize)]
pub struct ContextPack {
    pub files: Vec<Excerpt>,
    pub omitted: usize,
    pub used: usize,
}
#[derive(Debug, Serialize, Deserialize)]
pub struct Excerpt {
    pub path: String,
    pub start: usize,
    pub oid: String,
    pub body: String,
}

fn words(s: &str) -> BTreeSet<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.chars().count() >= 3)
        .map(str::to_lowercase)
        .filter(|s| {
            !matches!(
                s.as_str(),
                "the"
                    | "this"
                    | "that"
                    | "and"
                    | "then"
                    | "add"
                    | "for"
                    | "with"
                    | "from"
                    | "test"
                    | "all"
            )
        })
        .take(48)
        .collect()
}
fn text_candidate(file: &File) -> bool {
    let ext = file.path.rsplit('.').next().unwrap_or("");
    file.size <= 512 * 1024
        && !matches!(
            ext,
            "gif"
                | "webp"
                | "png"
                | "jpeg"
                | "jpg"
                | "blend"
                | "ttf"
                | "woff"
                | "woff2"
                | "bin"
                | "wasm"
                | "mp3"
                | "wav"
                | "ogg"
                | "zip"
                | "gz"
                | "glb"
                | "fbx"
        )
}
fn relevance(lines: &[&str], query: &BTreeSet<String>) -> (u32, usize) {
    let mut best = (0, 0);
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim_start().to_lowercase();
        let count = query
            .iter()
            .filter(|word| line.contains(word.as_str()))
            .count() as u32;
        let symbol = [
            "fn ",
            "pub fn ",
            "func ",
            "class ",
            "public ",
            "struct ",
            "enum ",
            "def ",
            "function ",
            "export ",
        ]
        .iter()
        .any(|p| line.starts_with(p));
        let score = count * if symbol { 15 } else { 5 };
        if score > best.0 {
            best = (score, i)
        }
    }
    best
}
impl Tree {
    pub async fn context(&self, query: &str, bytes: usize) -> Result<ContextPack> {
        self.context_with(query, bytes, &[]).await
    }
    pub async fn context_with(
        &self,
        query: &str,
        bytes: usize,
        hits: &[Symbol],
    ) -> Result<ContextPack> {
        let mut anchors = Map::new();
        for (i, hit) in hits.iter().take(64).enumerate() {
            if self
                .files
                .get(&hit.path)
                .is_some_and(|file| file.oid == hit.oid && file.size <= symbols::MAX_SOURCE)
            {
                anchors
                    .entry(hit.path.clone())
                    .or_insert((i as u32, hit.line.saturating_sub(1)));
            }
        }
        let query = words(query);
        let mut choices = self
            .files
            .iter()
            .filter(|(key, file)| text_candidate(file) || anchors.contains_key(*key))
            .map(|(key, file)| {
                let lower = file.path.to_lowercase();
                let rank = if lower.ends_with("agents.md") {
                    1500
                } else if self.spec.skills.contains(key) {
                    800
                } else if lower.ends_with("architecture.md") {
                    80
                } else if lower.ends_with("readme.md") {
                    10
                } else {
                    0
                };
                let score = rank
                    + if let Some((i, _)) = anchors.get(key) {
                        1200 - i * 12
                    } else {
                        query.iter().filter(|s| lower.contains(s.as_str())).count() as u32 * 12
                    };
                (std::cmp::Reverse(score), key.clone(), file)
            })
            .collect::<Vec<_>>();
        choices.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let mut reader = self.reader();
        let mut scores = vec![];
        let mut scanned = 0;
        for (std::cmp::Reverse(rank), key, f) in choices.into_iter().take(192) {
            if scanned + f.size > 8 * 1024 * 1024 {
                continue;
            }
            scanned += f.size;
            let Ok(body) = String::from_utf8(reader.read(&key).await?) else {
                continue;
            };
            if body.contains('\0') {
                continue;
            }
            let lines = body.lines().collect::<Vec<_>>();
            let budget = (bytes / 3).clamp(128, 4096);
            let (score, start) = if let Some(&(_, line)) =
                anchors.get(&key).filter(|(_, line)| *line < lines.len())
            {
                let mut start = line;
                let mut room = budget / 4;
                while start > 0 && start + 3 > line && lines[start - 1].len() < room {
                    start -= 1;
                    room -= lines[start].len() + 1;
                }
                (0, start)
            } else if f.path.to_lowercase().ends_with("agents.md") {
                (0, 0)
            } else {
                let (points, line) = relevance(&lines, &query);
                (points, line.saturating_sub(6))
            };
            let mut section = lines[start..]
                .iter()
                .take(100)
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            truncate(&mut section, budget);
            scores.push((
                std::cmp::Reverse(rank + score),
                Excerpt {
                    path: key,
                    oid: f.oid.clone(),
                    body: section,
                    start: start + 1,
                },
            ));
        }
        scores.sort_by_key(|s| s.0);
        let mut out = ContextPack::default();
        let mut seen = BTreeSet::new();
        for (_, mut e) in scores {
            if !seen.insert(e.oid.clone()) {
                continue;
            }
            let remaining = bytes.saturating_sub(out.used);
            if remaining < 128 {
                break;
            }
            truncate(&mut e.body, remaining.saturating_sub(120 + e.path.len()));
            let mut size = serde_json::to_vec(&e)?.len() + 1;
            while size > remaining && !e.body.is_empty() {
                let max = e.body.len().saturating_sub((size - remaining).max(8));
                truncate(&mut e.body, max);
                size = serde_json::to_vec(&e)?.len() + 1;
            }
            if e.body.is_empty() {
                continue;
            }
            out.used += size;
            out.files.push(e);
        }
        out.omitted = self.files.len().saturating_sub(out.files.len());
        Ok(out)
    }
}

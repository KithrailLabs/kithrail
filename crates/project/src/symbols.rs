//! A bounded, in-memory lexical index over authorized, content-checked text.
//! A hit is a navigation hint. The broker reads a fresh verified excerpt
//! before returning any source. Index entries have no executable semantics.
use super::*;

const MAX_FILES: usize = 8192;
const MAX_SCAN: u64 = 96 * 1024 * 1024;
const MAX_DEFINITIONS: usize = 80_000;
pub(super) const MAX_SOURCE: u64 = 2 * 1024 * 1024;
const MAX_IDENT: usize = 128;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Symbol {
    pub path: String,
    pub oid: Id,
    pub line: usize,
    pub kind: &'static str,
    pub name: String,
}
#[derive(Debug, Default, Clone, Serialize)]
pub struct Coverage {
    pub scanned: usize,
    pub skipped: usize,
    pub definitions: usize,
    pub bytes: u64,
}
#[derive(Debug)]
struct Definition {
    line: usize,
    kind: &'static str,
    name: String,
    lower: String,
    parts: String,
}
#[derive(Debug)]
struct Source {
    path: String,
    oid: Id,
    definitions: Vec<Definition>,
}

#[derive(Debug, Default)]
pub struct SymbolIndex {
    sources: Vec<Source>,
    pub coverage: Coverage,
}

fn indexable(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or_default();
    matches!(
        ext,
        "rs" | "py"
            | "pyi"
            | "gd"
            | "gdshader"
            | "js"
            | "jsx"
            | "mjs"
            | "cjs"
            | "ts"
            | "tsx"
            | "svelte"
            | "vue"
            | "go"
            | "java"
            | "swift"
            | "kt"
            | "kts"
            | "rb"
            | "lua"
            | "sh"
            | "bash"
            | "zig"
            | "cs"
            | "scala"
            | "php"
            | "dart"
    )
}

/// Retain whole names for exact matches, and split snake_case, camelCase
/// and acronym boundaries for natural-language requests.
fn split_name(s: &str) -> String {
    let mut parts = String::with_capacity(s.len() + 4);
    let mut chars = s.chars().peekable();
    let mut previous = None::<char>;
    while let Some(ch) = chars.next() {
        if !ch.is_alphanumeric() {
            previous = None;
            continue;
        }
        let boundary = match previous {
            None => true,
            Some(p) => {
                ch.is_numeric() != p.is_numeric()
                    || ch.is_uppercase()
                        && (p.is_lowercase() || chars.peek().is_some_and(|c| c.is_lowercase()))
            }
        };
        if boundary && !parts.is_empty() {
            parts.push(' ')
        }
        parts.extend(ch.to_lowercase());
        previous = Some(ch);
    }
    parts
}
fn useful(s: &str) -> bool {
    s.len() >= 2
        && !matches!(
            s,
            "the"
                | "are"
                | "and"
                | "from"
                | "for"
                | "you"
                | "has"
                | "can"
                | "not"
                | "in"
                | "on"
                | "of"
                | "as"
                | "to"
                | "if"
                | "is"
                | "at"
                | "or"
                | "that"
                | "with"
                | "this"
                | "when"
                | "then"
                | "add"
                | "new"
                | "set"
                | "get"
                | "file"
                | "function"
                | "method"
                | "class"
                | "write"
                | "update"
                | "make"
                | "change"
                | "fix"
                | "use"
                | "should"
                | "return"
                | "true"
                | "false"
                | "please"
        )
}
fn ident(s: &str) -> &str {
    let s = s.trim_start();
    let s = s.strip_prefix("r#").unwrap_or(s);
    s.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
        .next()
        .unwrap_or_default()
}
fn after_closing(s: &str, right: char) -> Option<&str> {
    s.split_once(right).map(|(_, rest)| rest.trim_start())
}

fn declaration(mut s: &str) -> Option<(&'static str, &str)> {
    for _ in 0..10 {
        let at = s.find(char::is_whitespace).unwrap_or(s.len());
        let (first, tail) = s.split_at(at);
        s = tail.trim_start();
        let kind = match first {
            "pub" | "pub(crate)" | "pub(super)" | "pub(self)" | "public" | "private"
            | "internal" | "protected" | "override" | "open" | "async" | "unsafe" | "inline"
            | "abstract" | "export" | "extern" | "default" | "declare" | "local" | "final"
            | "virtual" | "suspend" | "partial" | "readonly" | "static"
                if !tail.is_empty() =>
            {
                if first == "extern" && s.starts_with('"') {
                    s = after_closing(&s[1..], '"')?;
                }
                if first == "static" && s.split_whitespace().next().is_some_and(|w| w.contains(':'))
                {
                    return Some(("static", ident(s)));
                }
                continue;
            }
            "function" | "function*" | "func" | "fn" | "fun" | "def" => {
                if first == "func" && s.starts_with('(') {
                    s = after_closing(s, ')')?;
                }
                "function"
            }
            "class_name" | "class" => "class",
            "enum" => "enum",
            "struct" => "struct",
            "type" | "typealias" => "type",
            "interface" | "protocol" | "trait" => "interface",
            "mod" | "module" | "namespace" => "module",
            "macro_rules!" => "macro",
            "signal" => "signal",
            "const" if s.starts_with("fn ") => continue,
            "const" => "constant",
            "let" | "var" if s.contains("=>") || s.contains("= function") => "function",
            "#define" => "macro",
            _ => return None,
        };
        let name = ident(s);
        return (!name.is_empty()).then_some((kind, name));
    }
    None
}
/// A single explicitly named declaration is required for narrow edits.
/// Refuse partial indexes because there may be another definition below.
pub(super) fn unique_function(text: &str, title: &str) -> Option<(usize, String)> {
    // A separate preservation instruction is context for the model, never
    // the target of an edit. Keep ambiguous instructions in the tool loop.
    let names = title
        .split(". ")
        .flat_map(|line| line.split(['\n', ';']))
        .filter(|line| {
            let s = line
                .trim()
                .trim_end_matches(['.', '!'])
                .to_ascii_lowercase();
            !(s.starts_with("do not change ")
                || s.starts_with("do not edit ")
                || (s.starts_with("keep ") || s.starts_with("leave "))
                    && [" unchanged", " intact", " untouched"]
                        .iter()
                        .any(|suffix| s.ends_with(suffix)))
        })
        .flat_map(|s| s.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$'))
        .filter(|n| !n.is_empty())
        .collect::<BTreeSet<_>>();
    let defs = definitions(text, 4097);
    if defs.len() > 4096 {
        return None;
    }
    let mut matches = defs
        .into_iter()
        .filter(|f| f.kind == "function" && names.contains(f.name.as_str()));
    let d = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some((d.line, d.name))
}
fn definitions(text: &str, limit: usize) -> Vec<Definition> {
    let mut found = Vec::new();
    let mut block = None::<&str>;
    for (index, raw) in text.lines().enumerate() {
        if found.len() >= limit {
            break;
        }
        let mut s = raw.trim_start();
        if let Some(close) = block {
            if let Some((_, tail)) = s.split_once(close) {
                block = None;
                s = tail.trim_start()
            } else {
                continue;
            }
        }
        for (open, close) in [
            ("/*", "*/"),
            ("\"\"\"", "\"\"\""),
            ("'''", "'''"),
            ("<!--", "-->"),
        ] {
            if let Some(rest) = s.strip_prefix(open) {
                if let Some((_, tail)) = rest.split_once(close) {
                    s = tail.trim_start()
                } else {
                    block = Some(close);
                    break;
                }
            }
        }
        if block.is_some() || s.len() > 16384 {
            continue;
        }
        let Some((kind, name)) = declaration(s) else {
            continue;
        };
        if name.is_empty()
            || name.len() > MAX_IDENT
            || name.chars().next().is_some_and(char::is_numeric)
        {
            continue;
        }
        found.push(Definition {
            line: index + 1,
            kind,
            name: name.into(),
            lower: name.to_lowercase(),
            parts: split_name(name),
        });
    }
    found
}

impl SymbolIndex {
    /// Used only for a tree carrying this exact authority and file manifest.
    /// Untrusted snapshot IDs alone are insufficient to select a cached entry.
    pub fn key(tree: &Tree) -> Id {
        tree.fingerprint()
    }
    pub async fn build(tree: &Tree) -> Result<Self> {
        let mut index = Self::default();
        let mut reader = tree.reader();
        let mut files = tree
            .files
            .iter()
            .filter(|(_, file)| indexable(&file.path))
            .collect::<Vec<_>>();
        // Give source paths priority over generated copies.
        let repos = tree
            .spec
            .repos
            .iter()
            .map(|r| (&r.name, r))
            .collect::<std::collections::BTreeMap<_, _>>();
        files.sort_by_cached_key(|(_, file)| {
            let repo = repos[&file.repo];
            if within(&file.path, &repo.generated) {
                2
            } else if within(&file.path, &repo.writable) {
                0
            } else {
                1
            }
        });
        let mut seen = std::collections::BTreeMap::<&str, usize>::new();
        for (key, file) in files {
            if file.size > MAX_SOURCE
                || index.coverage.scanned >= MAX_FILES
                || index.coverage.bytes + file.size > MAX_SCAN
                || index.coverage.definitions >= MAX_DEFINITIONS
            {
                index.coverage.skipped += 1;
                continue;
            }
            if seen.contains_key(file.oid.as_str()) {
                // Matching a generated replica adds no new definitions.
                index.coverage.skipped += 1;
                continue;
            }
            let data = reader.read(key).await?;
            index.coverage.bytes += file.size;
            let Ok(body) = std::str::from_utf8(&data) else {
                index.coverage.skipped += 1;
                continue;
            };
            if body.contains('\0') {
                index.coverage.skipped += 1;
                continue;
            }
            index.coverage.scanned += 1;
            seen.insert(&file.oid, index.sources.len());
            let remaining = MAX_DEFINITIONS - index.coverage.definitions;
            let mut entries = definitions(body, remaining + 1);
            if entries.len() > remaining {
                entries.pop();
                index.coverage.skipped += 1;
            }
            if !entries.is_empty() {
                index.coverage.definitions += entries.len();
                index.sources.push(Source {
                    path: key.clone(),
                    oid: file.oid.clone(),
                    definitions: entries,
                });
            }
            if index.coverage.scanned % 32 == 0 {
                tokio::task::yield_now().await;
            }
        }
        Ok(index)
    }
    pub fn search(&self, query: &str, max: usize) -> Vec<Symbol> {
        use std::cmp::Reverse;
        let limit = max.min(128);
        if limit == 0 {
            return vec![];
        }
        let raw = query
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '$')
            .filter(|v| !v.is_empty() && v.len() <= MAX_IDENT)
            .take(80)
            .collect::<Vec<_>>();
        let exact = raw
            .iter()
            .map(|s| s.to_lowercase())
            .filter(|s| raw.len() == 1 || useful(s))
            .collect::<BTreeSet<_>>();
        let parts = raw
            .iter()
            .flat_map(|s| {
                split_name(s)
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|s| useful(s))
            .take(32)
            .collect::<BTreeSet<_>>();
        if parts.is_empty() && exact.is_empty() {
            return vec![];
        }
        let mut ranked = BTreeSet::new();
        for (source_id, source) in self.sources.iter().enumerate() {
            for (index, definition) in source.definitions.iter().enumerate() {
                let matched = definition
                    .parts
                    .split_whitespace()
                    .filter(|word| parts.contains(*word))
                    .count();
                let full = exact.contains(&definition.lower);
                if !full && matched == 0 {
                    continue;
                }
                let score = usize::from(full) * 1000
                    + 50 * matched.min(12)
                    + 10 * matched / definition.parts.split_whitespace().count().max(1)
                    + usize::from(definition.kind == "function");
                ranked.insert((Reverse(score), source_id, index));
                if ranked.len() > limit {
                    ranked.pop_last();
                }
            }
        }
        ranked
            .into_iter()
            .map(|(_, src, ix)| {
                let source = &self.sources[src];
                let d = &source.definitions[ix];
                Symbol {
                    path: source.path.clone(),
                    oid: source.oid.clone(),
                    name: d.name.clone(),
                    kind: d.kind,
                    line: d.line,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_definitions_and_ignore_comments() {
        let text = "/*\nfn unrelated() {}\n*/\nimpl Peripheral {\n pub(crate) async fn build_grid<T>() {}\n}\nclass_name BaseTrain\nfunc _updateRoute():\nexport default class TrainStation {}\nasync def load_stops():\nfunc (app *App) OpenWindow() {}\n// class Ignore\n   \"\"\"\ndef other():\n  \"\"\"\nsignal train_arrived()\n";
        let defs = definitions(text, 80);
        let names = defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "build_grid",
                "BaseTrain",
                "_updateRoute",
                "TrainStation",
                "load_stops",
                "OpenWindow",
                "train_arrived"
            ]
        );
        assert_eq!(defs[0].line, 5);
        assert_eq!(defs[2].parts, "update route");
        assert_eq!(definitions(text, 2).len(), 2);
        assert_eq!(split_name("StationIDToHTTP2"), "station id to http 2");
    }
}

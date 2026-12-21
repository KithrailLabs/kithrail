//! Resolve a request to edit several complete small files. Keep the choice
//! of existing paths in the broker. Ambiguous or incomplete requests go
//! through the normal inspection and editing protocol.
use super::*;

struct Reference<'a> {
    name: &'a str,
    call: bool,
}

fn identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}

fn file_tokens(title: &str) -> impl Iterator<Item = Reference<'_>> {
    let delimiter = |c: char| !c.is_alphanumeric() && !matches!(c, '_' | '-' | '.' | '/');
    title.split_inclusive(delimiter).filter_map(move |piece| {
        let raw = piece.trim_end_matches(delimiter);
        let name = raw.strip_prefix("./").unwrap_or(raw).trim_end_matches('.');
        let looks_like_path = name.contains('/')
            || name.rsplit_once('.').is_some_and(|(stem, ext)| {
                !stem.is_empty() && ext.chars().any(char::is_alphabetic)
            });
        // A method call such as budget.current(5, now) is usually an
        // instruction about code inside a file. Keep it for ambiguity
        // checks if the checkout actually has a file by that name.
        let call = piece.ends_with('(') && raw.split('.').all(identifier);
        looks_like_path.then_some(Reference { name, call })
    })
}

/// A cheap hint for choosing a planner. This does not authorize edits.
pub fn mentions_file(spec: &ProjectSpec, title: &str) -> bool {
    file_tokens(title).any(|reference| {
        let token = reference.name;
        !reference.call
            && relative(token)
            && spec.repos.iter().any(|r| {
                let path = token
                    .strip_prefix(&r.name)
                    .and_then(|s| s.strip_prefix('/'))
                    .unwrap_or(token);
                editable(spec, r, path)
                    || !path.contains('/')
                        && r.writable.iter().any(|rule| {
                            rule.rsplit('/').next() == Some(path)
                                || !rule.rsplit('/').next().unwrap_or_default().contains('.')
                        })
            })
    })
}

fn resolve<'a>(
    spec: &ProjectSpec,
    files: &'a Map<File>,
    title: &str,
    bytes: u64,
    count: usize,
) -> Option<Vec<&'a File>> {
    if count == 0 || title.len() > 4096 || title.contains(['\\', '*']) {
        return None;
    }
    let lower = title.to_lowercase();
    if lower.split(|c: char| !c.is_alphanumeric()).any(|w| {
        matches!(
            w,
            "delete" | "rename" | "move" | "create" | "copy" | "relocate"
        )
    }) || ["remove file", "new file", "remove the file", "add a file"]
        .iter()
        .any(|p| lower.contains(p))
    {
        return None;
    }
    let mut names = std::collections::BTreeMap::new();
    let mut calls = BTreeSet::new();
    for Reference { name, call } in file_tokens(title) {
        if call {
            calls.insert(name);
            continue;
        }
        if !relative(name) {
            return None;
        }
        names.entry(name).or_insert(None::<&File>);
        if names.len() > count * 3 {
            return None;
        }
    }
    if names.is_empty() {
        return None;
    }
    for (key, f) in files {
        let base = f.path.rsplit('/').next()?;
        for alias in [key.as_str(), &f.path, base] {
            if calls.contains(alias) {
                return None;
            }
            if let Some(found) = names.get_mut(alias) {
                if let Some(previous) = found
                    && (&previous.repo, &previous.path) != (&f.repo, &f.path)
                {
                    return None;
                }
                *found = Some(f);
            }
        }
    }
    let mut resolved = Map::new();
    for entry in names.into_values() {
        let file = entry?;
        let repo = spec.repos.iter().find(|r| r.name == file.repo)?;
        if file.size > bytes || !editable(spec, repo, &file.path) {
            return None;
        }
        resolved.insert(file.destination(), file);
        if resolved.len() > count {
            return None;
        }
    }
    Some(resolved.into_values().collect())
}

/// Shortcut for a project owner who has explicitly allocated one new
/// text file. Any ambiguity leaves selection to the normal tool loop.
fn creation<'a>(
    spec: &'a ProjectSpec,
    files: &Map<File>,
    title: &str,
) -> Option<(&'a str, &'a str)> {
    let mut writable = spec
        .repos
        .iter()
        .flat_map(|repo| repo.writable.iter().map(move |path| (repo, path)));
    let (repo, path) = writable.next()?;
    if writable.next().is_some()
        || !editable(spec, repo, path)
        || !repo.inputs.contains(path)
        || title.len() > 4096
        || !path
            .rsplit('/')
            .next()?
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| {
                !stem.is_empty()
                    && !ext.is_empty()
                    && ext.bytes().all(|b| b.is_ascii_alphanumeric())
            })
    {
        return None;
    }
    let (action, rest) = title.trim_start().split_once(' ')?;
    if !action.eq_ignore_ascii_case("create") {
        return None;
    }
    let dest = format!("{}/{path}", repo.name);
    let literal = rest.split_whitespace().next()?;
    let requested = literal.strip_suffix('.').unwrap_or(literal);
    if requested != path && requested != dest {
        return None;
    }
    let key = dest.to_ascii_lowercase();
    if files.keys().any(|s| {
        let s = s.to_ascii_lowercase();
        s == key
            || s.strip_prefix(&key)
                .is_some_and(|tail| tail.starts_with('/'))
            || key
                .strip_prefix(&s)
                .is_some_and(|tail| tail.starts_with('/'))
    }) {
        return None;
    }
    Some((&repo.name, path))
}

impl Tree {
    pub fn named_creation(&self, title: &str) -> Option<(&str, &str)> {
        creation(&self.spec, &self.files, title)
    }
    pub fn named_edit_targets(&self, title: &str, bytes: u64, count: usize) -> Option<Vec<&File>> {
        resolve(&self.spec, &self.files, title, bytes, count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (ProjectSpec, Map<File>) {
        let mut spec = example().unwrap().0;
        let mut repo = spec.repos.remove(0);
        repo.inputs = vec!["src".into(), "AGENTS.md".into()];
        repo.writable = vec!["src".into()];
        repo.generated = vec!["src/out".into()];
        spec.protected_paths = vec!["src/private.rs".into()];
        for name in ["api", "client"] {
            repo.name = name.to_owned();
            spec.repos.push(repo.clone());
        }
        let mut files = Map::new();
        for (name, path) in [
            ("api", "src/route.rs"),
            ("api", "src/stop.rs"),
            ("api", "src/stop.rs.bak"),
            ("api", "src/big.txt"),
            ("api", "src/out/asset.txt"),
            ("api", "src/private.rs"),
            ("api", "AGENTS.md"),
            ("api", "src/route_test.rs"),
            ("client", "src/route.rs"),
            ("client", "src/sign.txt"),
        ] {
            let f = File {
                repo: name.into(),
                path: path.into(),
                oid: String::new(),
                executable: false,
                size: if path == "src/big.txt" { 4096 } else { 64 },
            };
            files.insert(f.destination(), f);
        }
        (spec, files)
    }
    #[test]
    fn a_new_file_requires_an_unambiguous_explicit_destination() {
        let (mut spec, files) = fixture();
        let path = "src/new_test.rs";
        let task = "Create src/new_test.rs. Test the existing route.";
        assert!(creation(&spec, &files, task).is_none());
        spec.repos[1].writable.clear();
        spec.repos[0].writable = vec![path.into()];
        assert!(creation(&spec, &files, task).is_none());
        spec.repos[0].inputs.push(path.into());
        assert_eq!(creation(&spec, &files, task), Some(("api", path)));
        assert_eq!(
            creation(&spec, &files, "Create api/src/new_test.rs"),
            Some(("api", path))
        );
        for t in [
            "Don't create src/new_test.rs",
            "Create new_test.rs",
            "Create src/new_test.rs.bak",
            "Modify src/new_test.rs",
        ] {
            assert!(creation(&spec, &files, t).is_none());
        }
        for p in [
            "src/stop.rs",
            "src/STOP.rs",
            "src/stop.rs/child.rs",
            "src/private.rs",
            "src/.env.rs",
            "src/AGENTS.md",
            "src/out/test.txt",
        ] {
            spec.repos[0].writable = vec![p.into()];
            spec.repos[0].inputs.push(p.into());
            assert!(creation(&spec, &files, &format!("Create {p}")).is_none());
        }
    }
    #[test]
    fn resolves_exact_unique_names_across_allowed_directories() {
        let (spec, files) = fixture();
        let title = "Fix 'stop.rs', ./api/src/route.rs and src/sign.txt. Preserve stop.rs.";
        assert!(mentions_file(&spec, title));
        let found = resolve(&spec, &files, title, 2048, 3).unwrap();
        assert_eq!(
            found.iter().map(|f| f.destination()).collect::<Vec<_>>(),
            ["api/src/route.rs", "api/src/stop.rs", "client/src/sign.txt"]
        );
        assert!(resolve(&spec, &files, title, 2048, 2).is_none());
        assert_eq!(
            resolve(&spec, &files, "Change route_test.rs.", 2048, 1).unwrap()[0].path,
            "src/route_test.rs"
        );
    }
    #[test]
    fn method_calls_are_not_extra_paths_and_real_file_conflicts_require_inspection() {
        let (spec, files) = fixture();
        let code =
            "After budget.interrupt(5, now), check budget.current(5, now) and self.ui.refresh().";
        assert!(!mentions_file(&spec, code));
        let title = format!("In src/stop.rs, extend the test. {code}");
        assert!(mentions_file(&spec, &title));
        let selected = resolve(&spec, &files, &title, 2048, 1).unwrap();
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].path, "src/stop.rs");
        for text in [
            "Update stop.rs and route.rs(5)",
            "Update stop.rs with src/private.rs(123)",
            "Update stop.rs and AGENTS.md()",
            "Fix stop.rs and ./missing.rs()",
            "Change stop.rs and budget.current",
            "Update stop.rs and src/unknown.ext()",
        ] {
            assert!(resolve(&spec, &files, text, 2048, 4).is_none(), "{text}");
        }
    }
    #[test]
    fn falls_back_instead_of_skipping_an_ambiguous_or_unavailable_target() {
        let (spec, files) = fixture();
        for other in [
            "route.rs",
            "src/route.rs",
            "asset.txt",
            "AGENTS.md",
            "private.rs",
            "big.txt",
            "new.rs",
            "my_stop.rs",
            "rename the script",
            "create the settings",
            "delete them",
            "../stop.rs",
            "/src/stop.rs",
            "*.rs",
        ] {
            let title = format!("Update stop.rs and {other}.");
            assert!(resolve(&spec, &files, &title, 2048, 5).is_none(), "{title}");
        }
    }
}

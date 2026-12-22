//! Local models can propose a complete small function within a larger
//! file. Only use conservative, unambiguous lexical boundaries. A window
//! is never permission to edit a file. The ordinary broker checks still
//! apply to the reconstructed change and reviewers receive every hunk.
use super::*;
use std::ops::Range;

pub const MAX_NAMED_SOURCE: usize = 512 * 1024;

#[derive(Clone, Copy)]
enum Block {
    Indented,
    Braces,
}
struct Function {
    name: String,
    range: Range<usize>,
    style: Block,
}
pub struct EditWindow {
    source: String,
    function: Option<Function>,
    empty_code: bool,
}

fn span(text: &str, start: usize, style: Block) -> Option<Range<usize>> {
    let mut lines = text.split_inclusive('\n');
    let begin = lines
        .by_ref()
        .take(start.checked_sub(1)?)
        .map(str::len)
        .sum::<usize>();
    let header = lines.next()?;
    let indent = &header[..header.len() - header.trim_start().len()];
    if !header.trim_end().ends_with(match style {
        Block::Indented => ':',
        Block::Braces => '{',
    }) || !header.contains('(')
        || !header.contains(')')
    {
        return None;
    }
    let mut finish = None;
    let mut offset = begin + header.len();
    for line in lines {
        offset += line.len();
        if line.trim().is_empty() {
            continue;
        }
        let body = line.strip_prefix(indent);
        if !body.is_some_and(|s| s.starts_with([' ', '\t'])) {
            if matches!(style, Block::Indented) {
                break;
            }
            if body?.trim_end() != "}" {
                return None;
            }
            return Some(begin..offset);
        }
        finish = Some(offset);
    }
    matches!(style, Block::Indented).then_some(begin..finish?)
}

impl EditWindow {
    /// A task may include an explicit starting file. Only the caller that
    /// has already resolved an unambiguous, writable, missing path can use
    /// this shortcut. References retrieved from the project are never used
    /// as templates. Ordinary functions still pass through select/apply.
    pub fn new_file(path: &str, title: &str, limit: usize) -> Option<Self> {
        const MARKER: &str = "Start from this template.\n```";
        let normalized = title.replace("\r\n", "\n");
        let Some((instructions, block)) = normalized.trim_end().split_once(MARKER) else {
            return Self::select(path, title, String::new(), limit);
        };
        let (language, rest) = block.split_once('\n')?;
        let template = rest.strip_suffix("```")?;
        if instructions.contains("```")
            || !instructions.ends_with(char::is_whitespace)
            || !language.bytes().all(|b| b.is_ascii_alphanumeric())
            || !template.ends_with('\n')
            || template.contains("```")
            || template.contains('\r')
            || template.trim().is_empty()
            || template.len() > limit
        {
            return None;
        }
        Self::select(path, instructions, template.to_owned(), limit)
    }

    pub fn select(path: &str, title: &str, source: String, limit: usize) -> Option<Self> {
        if source.len() > MAX_NAMED_SOURCE || source.contains('\0') || limit == 0 {
            return None;
        }
        let function = Self::target(path, title, &source, limit);
        if function.is_none() && source.len() > limit {
            return None;
        }
        let empty_code = source.is_empty()
            && matches!(
                path.rsplit('.').next(),
                Some("rs" | "ts" | "js" | "go" | "swift" | "kt" | "py" | "gd" | "sh")
            );
        Some(Self {
            source,
            function,
            empty_code,
        })
    }

    fn target(path: &str, title: &str, source: &str, limit: usize) -> Option<Function> {
        let style = match path.rsplit('.').next()? {
            "py" | "gd" => Block::Indented,
            "rs" | "ts" | "js" | "go" | "swift" | "kt" => Block::Braces,
            _ => return None,
        };
        // A named Rust test can have a fragile module path, attributes,
        // imports and sibling tests. Keep those bytes outside the model's
        // edit even if the complete file would fit into a single reply.
        let small = source.len() <= limit;
        if small && (!path.ends_with(".rs") || !source.contains("#[test]")) {
            return None;
        }
        let (line, name) = symbols::unique_function(source, title)?;
        let range = span(source, line, style)?;
        if small && source[..range.start].lines().next_back()?.trim() != "#[test]" {
            return None;
        }
        if range.len() > limit {
            return None;
        }
        let snippet = &source[range.clone()];
        if snippet.contains('\r') && (snippet.replace("\r\n", "").contains(['\r', '\n'])) {
            return None;
        }
        Some(Function { name, range, style })
    }
    pub fn function(&self) -> Option<&str> {
        self.function.as_ref().map(|f| f.name.as_str())
    }
    /// Pair a staged function with its counterpart in the pinned file.
    /// A previous edit can have moved it, so never reuse the staged offsets
    /// or fall back to sending the surrounding file.
    pub fn pinned_function<'a>(
        &self,
        path: &str,
        title: &str,
        pinned: &'a str,
        limit: usize,
    ) -> Option<&'a str> {
        let name = self.function()?;
        if pinned.len() > MAX_NAMED_SOURCE || pinned.contains('\0') {
            return None;
        }
        let original = Self::target(path, title, pinned, limit)?;
        let text = &pinned[original.range];
        (original.name == name
            && text != self.original()
            && text.lines().next() == self.original().lines().next())
        .then_some(text)
    }
    pub fn original(&self) -> &str {
        self.function
            .as_ref()
            .map_or(&self.source, |f| &self.source[f.range.clone()])
    }
    pub fn apply(&self, content: String) -> Result<String> {
        if self.function.is_none() && !self.empty_code {
            return Ok(content);
        }
        let before = self.original();
        let mut edited = content.replace("\r\n", "\n");
        // Accept one exact Markdown envelope for a function or new
        // code file. Never strip it from documentation. Named functions
        // still have to match the signature and selected window.
        if let Some((header, rest)) = edited.split_once('\n')
            && header.starts_with("```")
            && header[3..].bytes().all(|b| b.is_ascii_alphanumeric())
            && let Some(body) = rest.trim_end_matches('\n').strip_suffix("\n```")
            && !body.contains("```")
        {
            edited = body.to_owned();
        }
        ensure!(
            !edited.contains(['\0', '\r']) && !edited.is_empty() && edited.len() <= 32768,
            "invalid source replacement"
        );
        let Some(f) = &self.function else {
            ensure!(
                !edited.trim().is_empty() && !edited.starts_with("```"),
                "expected plain source code"
            );
            if !edited.ends_with('\n') {
                edited.push('\n');
            }
            return Ok(edited);
        };
        ensure!(
            before.lines().next() == edited.lines().next(),
            "the named function signature must be preserved"
        );
        let end = edited.trim_end_matches('\n').len();
        edited.truncate(end);
        if before.ends_with('\n') {
            edited.push('\n');
        }
        ensure!(
            span(&edited, 1, f.style) == Some(0..edited.len()),
            "the response must contain only the selected function"
        );
        if before.contains("\r\n") {
            edited = edited.replace('\n', "\r\n");
        }
        let mut complete = self.source.clone();
        complete.replace_range(f.range.clone(), &edited);
        Ok(complete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_comparison_reselects_only_the_same_unambiguous_function() {
        let path = "demo/cart.py";
        let title = "Fix amount in cart.py";
        let prefix = "# other source\n".repeat(20);
        let draft = format!("{prefix}def amount(n):\n    return n + 1\n");
        let window = EditWindow::select(path, title, draft.clone(), 96).unwrap();
        let original = "def amount(n):\n    return n - 1\n";
        let pinned = format!("{prefix}# Moved\ndef helper():\n    return 42\n{original}");
        let compare = |s: &str| {
            window
                .pinned_function(path, title, s, 96)
                .map(str::to_string)
        };
        assert_eq!(compare(&pinned).as_deref(), Some(original));
        for invalid in [
            draft,
            pinned.replace("amount(n)", "amount(a)"),
            pinned.replace("amount", "total"),
            format!("{pinned}{original}"),
            format!("{pinned}\0"),
        ] {
            assert!(compare(&invalid).is_none());
        }
        assert!(window.pinned_function(path, title, &pinned, 8).is_none());
    }

    #[test]
    fn edits_only_a_single_named_function_preserving_siblings_and_line_endings() -> Result<()> {
        let prefix = "# Template\r\n".repeat(200);
        let suffix = "\r\n    def other(self):\r\n        return 123\r\n";
        let before = format!("{prefix}    def size(self):\r\n        return 0\r\n{suffix}");
        let title = "Fix size in cart.py";
        let window = EditWindow::select("demo/cart.py", title, before.clone(), 120).unwrap();
        assert_eq!(window.function(), Some("size"));
        assert_eq!(
            window.original(),
            "    def size(self):\r\n        return 0\r\n"
        );
        assert_eq!(
            window.apply("    def size(self):\n        return len(self.items)".into())?,
            before.replace("return 0", "return len(self.items)")
        );
        for invalid in [
            "def another(self):\n    pass",
            "    def size(self):\n        pass\n    x=7",
            "    def size(self):",
        ] {
            assert!(window.apply(invalid.into()).is_err());
        }
        assert!(EditWindow::select("cart.py", "Fix size and other", before.clone(), 120).is_none());
        assert!(
            EditWindow::select("cart.py", "Keep size unchanged", before.clone(), 120).is_none()
        );
        let selected = EditWindow::select(
            "cart.py",
            "Fix size in cart.py. Keep the other method unchanged.",
            before.clone(),
            120,
        )
        .unwrap();
        assert_eq!(selected.function(), Some("size"));
        assert!(EditWindow::select("cart.py", title, before.repeat(2), 120).is_none());
        assert!(EditWindow::select("cart.py", "Fix sizes", before.clone(), 120).is_none());
        assert!(EditWindow::select("cart.py", title, before, 10).is_none());
        Ok(())
    }
    #[test]
    fn new_file_uses_one_explicit_template_only() -> Result<()> {
        let file = "tests/item.rs";
        let request = "Create tests/item.rs. Complete example.";
        let imports = "use items::Item;\n\n#[test]\n";
        let function = "fn example() {\n    let item = Item::default();\n}\n";
        let body = format!("{imports}{function}");
        let fenced = format!("```rust\n{body}```");
        let title = format!("{request} Start from this template.\n{fenced}\n");
        for text in [title.clone(), title.replace('\n', "\r\n")] {
            let entry = EditWindow::new_file(file, &text, body.len()).unwrap();
            assert_eq!(entry.function(), Some("example"));
            assert_eq!(entry.original(), function);
            let modified = function.replace("\n}", "\n    assert!(item.ready());\n}");
            assert_eq!(
                entry.apply(modified.clone())?,
                format!("{imports}{modified}")
            );
            assert!(entry.apply(format!("#[ignore]\n{modified}")).is_err());
        }
        // Unmarked code can be an example or a rejected proposal.
        assert!(
            EditWindow::new_file(file, &format!("{request}\n{fenced}"), 1024)
                .unwrap()
                .original()
                .is_empty()
        );
        assert!(EditWindow::new_file(file, &title, body.len() - 1).is_none());
        for invalid in [
            format!("{title}and change something else"),
            format!("{fenced} {title}"),
            format!("{title}{fenced}"),
            title.replace("```rust", "```rust # extra"),
            title.replace(&body, "\n"),
            title.replace("Item", "\0"),
        ] {
            assert!(EditWindow::new_file(file, &invalid, 1024).is_none());
        }
        Ok(())
    }

    #[test]
    fn unwraps_one_complete_code_file_but_preserves_markdown() -> Result<()> {
        let rust = EditWindow::select("lib.rs", "Create lib.rs", String::new(), 512).unwrap();
        let fenced = "```rust\r\nfn hello() {}\r\n```\r\n";
        assert_eq!(rust.apply(fenced.into())?, "fn hello() {}\n");
        assert!(rust.apply(fenced.repeat(2)).is_err());
        let md = EditWindow::select("doc.md", "Create doc.md", String::new(), 512).unwrap();
        assert_eq!(md.apply(fenced.into())?, fenced);
        Ok(())
    }
    #[test]
    fn a_named_rust_test_keeps_its_module_path_attributes_and_siblings() -> Result<()> {
        let prefix = "#[path = \"../src/item.rs\"]\nmod item;\nuse item::value;\n\n#[test]\n";
        let body = "fn sample() {\n    value();\n}\n";
        let suffix = "\n#[test]\nfn other() {\n    value();\n}\n";
        let source = format!("{prefix}{body}{suffix}");
        let select =
            |title: &str| EditWindow::select("case.rs", title, source.clone(), 2048).unwrap();
        let window = select("In case.rs complete sample. Keep other unchanged.");
        assert_eq!(window.function(), Some("sample"));
        assert_eq!(window.original(), body);
        let edited = "fn sample() {\n    assert_eq!(value(), 8);\n}\n";
        for answer in [edited.to_owned(), format!("```rust\n{edited}```\n")] {
            assert_eq!(window.apply(answer)?, format!("{prefix}{edited}{suffix}"));
        }
        for bad in [
            format!("```rust\n{edited}```\nOther text"),
            format!("```rust\n{edited}```\n```rust\n{body}```"),
            format!("```rust\n{edited}{suffix}```"),
            format!("```rust\n{prefix}{edited}```"),
        ] {
            assert!(window.apply(bad).is_err());
        }
        assert_eq!(
            select("Update sample and other in case.rs").original(),
            source
        );
        assert_eq!(select("Change the imports").original(), source);
        Ok(())
    }
    #[test]
    fn preserves_nested_rust_braces_and_trailing_text_without_final_newline() -> Result<()> {
        let start = "// untouched\n".repeat(120);
        let body = "pub fn occupied(free: i32) -> bool {\n    if free > 0 {\n        return false;\n    }\n    false\n}";
        let source = format!("{start}{body}");
        let window = EditWindow::select("lib.rs", "Correct occupied", source.clone(), 150).unwrap();
        assert_eq!(window.original(), body);
        let updated = format!("{}\n", body.replace("\n    false\n", "\n    true\n"));
        assert_eq!(
            window.apply(updated)?,
            source.replace("\n    false\n", "\n    true\n")
        );
        assert!(window.apply(format!("{body}\nfn injected() {{}}")).is_err());
        assert!(
            EditWindow::select(
                "lib.rs",
                "Correct occupied",
                source.trim_end_matches('}').into(),
                150
            )
            .is_none()
        );
        Ok(())
    }
}

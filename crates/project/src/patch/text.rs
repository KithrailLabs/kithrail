//! Generate small text patches without writing plaintext files or needing a
//! local Git installation on a contributor's machine. Leave large matrices,
//! binary files and unusual encodings to the Git fallback.
use super::{blob_hash, path_name};
use std::{collections::HashMap, fmt::Write};

const MAX_BYTES: usize = 256 * 1024;
const MAX_LINES: usize = 16_384;
const MAX_CELLS: usize = 512 * 1024;
const CONTEXT: usize = 3;

type Row<'a> = (char, &'a str);

fn edits<'a>(old: &[&'a str], new: &[&'a str]) -> Option<Vec<Row<'a>>> {
    let prefix = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let left = &old[prefix..old.len() - suffix];
    let right = &new[prefix..new.len() - suffix];
    let width = right.len() + 1;
    let cells = (left.len() + 1) * width;
    if cells > MAX_CELLS {
        return None;
    }

    // Compare line IDs in the inner loop so repeated long lines cannot
    // make the cost of a matrix cell depend on untrusted line lengths.
    let mut ids = HashMap::new();
    let mut intern = |&line: &&'a str| {
        let next = ids.len();
        *ids.entry(line).or_insert(next)
    };
    let a = left.iter().map(&mut intern).collect::<Vec<_>>();
    let b = right.iter().map(intern).collect::<Vec<_>>();
    let mut lcs = vec![0u16; cells];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            let at = i * width + j;
            lcs[at] = if a[i] == b[j] {
                1 + lcs[at + width + 1]
            } else {
                lcs[at + width].max(lcs[at + 1])
            };
        }
    }
    let mut rows = Vec::with_capacity(old.len() + new.len());
    rows.extend(old[..prefix].iter().map(|&s| (' ', s)));
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        let at = i * width + j;
        if i < a.len() && j < b.len() && a[i] == b[j] {
            rows.push((' ', left[i]));
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && lcs[at + width] >= lcs[at + 1]) {
            rows.push(('-', left[i]));
            i += 1;
        } else {
            rows.push(('+', right[j]));
            j += 1;
        }
    }
    rows.extend(old[old.len() - suffix..].iter().map(|&s| (' ', s)));
    Some(rows)
}

fn range(prior: usize, count: usize) -> String {
    match count {
        0 => format!("{prior},0"),
        1 => (prior + 1).to_string(),
        _ => format!("{},{count}", prior + 1),
    }
}

fn hunks(out: &mut String, rows: &[Row<'_>]) {
    let mut spans = Vec::<std::ops::Range<usize>>::new();
    for (i, (op, _)) in rows.iter().enumerate() {
        if *op == ' ' {
            continue;
        }
        let start = i.saturating_sub(CONTEXT);
        let end = (i + 1 + CONTEXT).min(rows.len());
        if let Some(last) = spans.last_mut().filter(|last| last.end >= start) {
            last.end = end;
        } else {
            spans.push(start..end);
        }
    }
    let (mut old, mut new, mut prev) = (0, 0, 0);
    for span in spans {
        let skip = span.start - prev;
        let hunk = &rows[span.clone()];
        let a = hunk.iter().filter(|(op, _)| *op != '+').count();
        let b = hunk.iter().filter(|(op, _)| *op != '-').count();
        writeln!(
            out,
            "@@ -{} +{} @@",
            range(old + skip, a),
            range(new + skip, b)
        )
        .unwrap();
        for &(op, line) in hunk {
            out.push(op);
            out.push_str(line);
            if !line.ends_with('\n') {
                out.push_str("\n\\ No newline at end of file\n");
            }
        }
        old += skip + a;
        new += skip + b;
        prev = span.end;
    }
}

pub(super) fn render(
    path: &str,
    executable: bool,
    old: Option<&[u8]>,
    new: Option<&[u8]>,
) -> Option<String> {
    let before = old.unwrap_or_default();
    let after = new.unwrap_or_default();
    if before.len() + after.len() > MAX_BYTES || before.contains(&0) || after.contains(&0) {
        return None;
    }
    let lines = |s: &[u8]| s.iter().filter(|&&c| c == b'\n').count();
    if lines(before) + lines(after) > MAX_LINES {
        return None;
    }
    let left = std::str::from_utf8(before)
        .ok()?
        .split_inclusive('\n')
        .collect::<Vec<_>>();
    let right = std::str::from_utf8(after)
        .ok()?
        .split_inclusive('\n')
        .collect::<Vec<_>>();
    let rows = edits(&left, &right)?;
    let a = path_name('a', path);
    let b = path_name('b', path);
    let mut out = format!("diff --git {a} {b}\n");
    let mode = if executable { "100755" } else { "100644" };
    if old.is_none() {
        writeln!(out, "new file mode {mode}").unwrap();
    }
    if new.is_none() {
        writeln!(out, "deleted file mode {mode}").unwrap();
    }
    let hash = |bytes: Option<&[u8]>| bytes.map(blob_hash).unwrap_or_else(|| "0".repeat(40));
    write!(out, "index {}..{}", hash(old), hash(new)).unwrap();
    if old.is_some() && new.is_some() {
        write!(out, " {mode}").unwrap();
    }
    out.push('\n');
    if !rows.is_empty() {
        writeln!(
            out,
            "--- {}\n+++ {}",
            if old.is_none() { "/dev/null" } else { &a },
            if new.is_none() { "/dev/null" } else { &b }
        )
        .unwrap();
        hunks(&mut out, &rows);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, process::Command};

    #[test]
    fn complex_or_binary_inputs_use_git() {
        for old in [
            vec![0],
            vec![0xfe],
            vec![b'X'; MAX_BYTES + 1],
            vec![b'\n'; MAX_LINES + 1],
        ] {
            assert!(render("x", false, Some(&old), None).is_none());
        }
        assert!(
            render(
                "x",
                false,
                Some(&b"a\n".repeat(750)),
                Some(&b"b\n".repeat(750))
            )
            .is_none()
        );
    }

    #[test]
    fn git_applies_rendered_changes_to_the_exact_blobs() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let git = |args: &[&str]| -> anyhow::Result<_> {
            let result = Command::new("/usr/bin/git")
                .current_dir(root)
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("HOME", root)
                .args(args)
                .output()?;
            anyhow::ensure!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            Ok(String::from_utf8(result.stdout)?)
        };
        git(&["init", "-q", "-b", "main"])?;
        fs::create_dir(root.join("src"))?;
        let choices = [
            None,
            Some(""),
            Some("a"),
            Some("a\n"),
            Some("A\r\n \r\n\r\n"),
            Some("a\nb\nc\nb\nc\na"),
            Some("+++\n---\n@@\nü 🚀\n"),
            Some("a\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nm\n"),
            Some("HEAD\nb\nc\nd\ne\nf\ng\nh\ni\nj\nk\nl\nTAIL\n"),
        ];
        let mut patch = String::new();
        let mut expected = Vec::new();
        for (i, old) in choices.into_iter().enumerate() {
            for (j, new) in choices.into_iter().enumerate() {
                if old == new {
                    continue;
                }
                let path = format!("src/{i}-{j} launch ☆");
                if let Some(s) = old {
                    fs::write(root.join(&path), s)?;
                }
                if let Some(s) = new {
                    expected.push(format!("100644 {} 0\t{path}\0", blob_hash(s.as_bytes())));
                }
                let delta =
                    render(&path, false, old.map(str::as_bytes), new.map(str::as_bytes)).unwrap();
                if i == 7 && j == 8 {
                    assert_eq!(delta.matches("\n@@ ").count(), 2);
                }
                patch.push_str(&delta);
            }
        }
        git(&["add", "src"])?;
        fs::write(root.join("changes.patch"), patch)?;
        git(&["apply", "--cached", "changes.patch"])?;
        expected.sort_by_key(|s| s.split_once('\t').unwrap().1.to_owned());
        assert_eq!(git(&["ls-files", "--stage", "-z"])?, expected.concat());
        Ok(())
    }
}

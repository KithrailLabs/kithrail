//! Deterministic outline for explicit human directions. Only split when a
//! boundary is clear. The full objective is always passed to each author.
use super::*;

fn label(line: &str) -> &str {
    let mut s = line.trim();
    for prefix in ["- [ ] ", "* [ ] ", "- ", "* ", "• "] {
        if let Some(t) = s.strip_prefix(prefix) {
            s = t.trim_start();
            break;
        }
    }
    let rest = s.trim_start_matches(|ch: char| ch.is_ascii_digit());
    if rest.len() < s.len()
        && let Some(t) = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))
    {
        s = t.trim_start()
    }
    s
}

fn action(s: &str) -> bool {
    matches!(
        s.split_whitespace().next(),
        Some(
            "add"
                | "change"
                | "implement"
                | "write"
                | "create"
                | "build"
                | "design"
                | "update"
                | "fix"
                | "prepare"
                | "improve"
                | "draft"
                | "document"
                | "integrate"
                | "connect"
                | "refactor"
                | "remove"
                | "introduce"
                | "support"
                | "generate"
                | "replace"
                | "restore"
                | "ensure"
                | "check"
                | "verify"
                | "test"
                | "run"
                | "validate"
                | "render"
        )
    )
}

fn sequential(line: &str) -> (&str, bool) {
    let s = label(line).trim_start_matches([',', ' ']);
    let lower = s.to_ascii_lowercase();
    for marker in [
        "then ",
        "then, ",
        "next, ",
        "finally, ",
        "after that, ",
        "after both, ",
        "once complete, ",
    ] {
        if lower.starts_with(marker) {
            return (s[marker.len()..].trim_start(), true);
        }
    }
    for marker in [
        "in parallel, ",
        "in parallel ",
        "independently, ",
        "also, ",
        "also ",
    ] {
        if lower.starts_with(marker) {
            return (s[marker.len()..].trim_start(), false);
        }
    }
    (s, false)
}

// Positions are UTF-8 byte offsets. ASCII folding retains byte lengths.
fn clauses(title: &str) -> Vec<&str> {
    let lower = title.to_ascii_lowercase();
    let mut out = vec![];
    let mut start = 0;
    let mut quote = None;
    let mut depth = 0usize;
    let mut escape = false;
    let mut fenced = false;
    let mut skip_to = 0;
    for (i, ch) in title.char_indices() {
        if i < start || i < skip_to {
            continue;
        }
        if escape {
            escape = false;
            continue;
        }
        if ch == '\\' {
            escape = true;
            continue;
        }
        if let Some(end) = quote {
            if ch == end {
                quote = None;
            }
            continue;
        }
        if ch == '`' && lower[i..].starts_with("```") {
            fenced = !fenced;
            skip_to = i + 3;
            continue;
        }
        if fenced {
            continue;
        }
        match ch {
            '"' | '“' | '‘' | '`' => {
                quote = Some(match ch {
                    '“' => '”',
                    '‘' => '’',
                    _ => ch,
                });
                continue;
            }
            '\'' if i == 0 || !title[..i].ends_with(|c: char| c.is_alphanumeric()) => {
                quote = Some(ch);
                continue;
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > 0 {
            continue;
        }
        let tail = &lower[i..];
        let cut = if ch == '\n' && lower[i + 1..].trim_start().starts_with("```") {
            0
        } else if ch == '\n' {
            1
        } else if ch == ';' && tail[1..].starts_with(char::is_whitespace) {
            // "mod source; and import ..." is one instruction, whereas
            // "Fix x; and update y" separates two explicit actions.
            if let Some(next) = tail[1..].trim_start().strip_prefix("and ") {
                if action(next.trim_start()) || sequential(next).1 {
                    tail.len() - next.len()
                } else {
                    0
                }
            } else {
                1
            }
        } else if ch == ' ' && tail.starts_with(" and then ") {
            5
        } else if ch == ' ' && tail.starts_with(" then ") && action(tail[6..].trim_start()) {
            1
        } else if ch == ' '
            && tail.starts_with(" and ")
            && action(tail[5..].trim_start())
            && action(sequential(&lower[start..i]).0)
            && lower[start..i].split_whitespace().count() >= 3
        {
            5
        } else {
            0
        };
        if cut > 0 {
            let s = title[start..i].trim().trim_end_matches(',');
            if !s.is_empty() {
                out.push(s)
            }
            start = i + cut;
        }
    }
    if let Some(t) = title.get(start..).map(str::trim).filter(|s| !s.is_empty()) {
        out.push(t)
    }
    out
}

fn prerequisite(s: &str) -> bool {
    [
        "verify ",
        "ensure ",
        "check that ",
        "validate ",
        "run the tests",
        "run tests",
        "must ",
        "do not ",
        "don't ",
        "without ",
        "preserve ",
        "keep ",
    ]
    .iter()
    .any(|m| s.starts_with(m))
}

fn short(text: &str, max: usize) -> String {
    let mut s = text.to_owned();
    kithrail_project::truncate(&mut s, max);
    s
}

#[derive(Default)]
struct Phase<'a> {
    steps: Vec<&'a str>,
    checks: Vec<&'a str>,
}

fn phases(title: &str) -> Vec<Phase<'_>> {
    let mut phases = vec![Phase::default()];
    let mut known = BTreeSet::new();
    let mut criteria = false;
    let parts = clauses(title);
    for (n, part) in parts.iter().enumerate() {
        let (item, after) = sequential(part);
        if item.is_empty() {
            continue;
        }
        let lower = item.to_ascii_lowercase();
        let header = [
            "acceptance criteria:",
            "acceptance:",
            "done when:",
            "constraints:",
        ]
        .into_iter()
        .find(|header| lower.starts_with(header));
        if header.is_some() || criteria || (prerequisite(&lower) && !known.is_empty()) {
            if let Some(prefix) = header {
                criteria = true;
                let rest = item[prefix.len()..].trim();
                if !rest.is_empty() {
                    phases.last_mut().unwrap().checks.push(rest);
                }
            } else {
                phases.last_mut().unwrap().checks.push(item);
            }
            continue;
        }
        if item.ends_with(':') && n + 1 < parts.len() {
            continue;
        }
        if !known.insert(lower.trim_end_matches('.').trim().to_string()) {
            continue;
        }
        if after && !phases.last().unwrap().steps.is_empty() {
            phases.push(Phase::default());
        }
        phases.last_mut().unwrap().steps.push(item);
    }
    if phases[0].steps.is_empty() {
        phases[0].steps.push(title.trim());
    }
    phases
}

pub(super) fn explicit_steps(title: &str) -> bool {
    let waves = phases(title);
    waves.len() > 1 || waves[0].steps.len() > 1
}

pub(super) fn tasks(title: &str, c: &Classification, spec: &ProjectSpec) -> Result<Vec<Work>> {
    let phases = phases(title);
    let split = phases.len() > 1 || phases[0].steps.len() > 1;
    let mut tasks = vec![];
    let mut depends = vec![];
    let mut checks = vec![];
    for phase in phases {
        let mut wave = vec![];
        for item in phase.steps {
            let key = format!("work{}", tasks.len() + 1);
            let title = short(item, 4096);
            let mut criteria = vec![format!(
                "Demonstrate the requested outcome for “{}” with reproducible evidence.",
                short(item, 1900)
            )];
            for check in phase.checks.iter().chain(&checks) {
                if criteria.len() >= 31 {
                    break;
                }
                let value = short(check, 2048);
                if !criteria.contains(&value) {
                    criteria.push(value)
                }
            }
            if !spec.checks.is_empty() {
                criteria.push(
                    "All required project checks succeed on the resulting combined snapshot."
                        .into(),
                )
            }
            let domain = if split {
                rules(item).domain
            } else {
                c.domain.clone()
            };
            wave.push(key.clone());
            tasks.push(work(
                Step {
                    key,
                    title,
                    domain,
                    criteria,
                    depends: depends.clone(),
                    risk: c.risk,
                    difficulty: c.difficulty,
                },
                c.risk,
                c.seconds,
                spec,
            ));
        }
        checks.extend(phase.checks);
        depends = wave;
    }
    check_plan(&tasks)?;
    Ok(tasks)
}

/// A model is allowed to expand a broad objective. Do not let it omit an
/// explicit set of independent deliverables, erase an ordering constraint or
/// substitute a different file. Full validation of behavior happens in-guest.
pub(super) fn follows(title: &str, tasks: &[Work]) -> bool {
    let waves = phases(title);
    let mut level = std::collections::BTreeMap::<&str, usize>::new();
    let mut counts = vec![];
    for t in tasks {
        let mut index = 0;
        for dep in &t.depends {
            let Some(n) = level.get(dep.as_str()) else {
                return false;
            };
            index = index.max(n + 1);
        }
        level.insert(&t.key, index);
        if index >= counts.len() {
            counts.resize(index + 1, 0usize)
        }
        counts[index] += 1;
    }
    if counts.len() < waves.len()
        || tasks.len() < waves.iter().map(|w| w.steps.len()).sum::<usize>()
    {
        return false;
    }
    let text = tasks
        .iter()
        .flat_map(|t| {
            std::iter::once(t.title.as_str()).chain(t.criteria.iter().map(String::as_str))
        })
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();
    let words = |s: &str| {
        s.split(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '_' | '-' | '/' | '.'))
            .map(|word| word.trim_matches('.'))
            .filter(|w| w.len() > 1)
            .map(str::to_lowercase)
            .collect::<BTreeSet<_>>()
    };
    let request = words(title);
    let response = words(&text);
    if request.iter().any(|word| {
        word.rsplit_once('.').is_some_and(|(name, extension)| {
            !name.is_empty()
                && matches!(
                    extension,
                    "rs" | "js"
                        | "ts"
                        | "tsx"
                        | "py"
                        | "sh"
                        | "c"
                        | "cpp"
                        | "md"
                        | "go"
                        | "gd"
                        | "tscn"
                        | "java"
                        | "svelte"
                        | "swift"
                        | "css"
                        | "html"
                        | "toml"
                        | "yaml"
                        | "txt"
                        | "json"
                        | "glb"
                        | "svg"
                )
        }) && !response
            .iter()
            .any(|r| r == word || r.ends_with(&format!("/{word}")))
    }) {
        return false;
    }
    if waves.len() == 1 && waves[0].steps.len() == 1 {
        return true;
    }
    let mut previous = None;
    // Account for extra preparatory steps inserted by the planner.
    for wave in waves {
        let start = previous.map_or(0, |i| i + 1);
        let Some(index) = (start..counts.len()).find(|i| counts[*i] >= wave.steps.len()) else {
            return false;
        };
        previous = Some(index);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(s: &str) -> Vec<Work> {
        tasks(
            s,
            &rules(s),
            &ProjectSpec::observe("Example", "Provide a timetable"),
        )
        .unwrap()
    }
    #[test]
    fn respects_order_parallelism_and_criteria() {
        let input = "Railway updates:\n- Implement the route index\n- Design station artwork\nThen write an integration test\nFinally, document the new feature\nAcceptance criteria:\n- The README includes a map";
        let graph = parse(input);
        assert_eq!(graph.len(), 4);
        assert!(graph[0].depends.is_empty() && graph[1].depends.is_empty());
        assert_eq!(graph[2].depends, ["work1", "work2"]);
        assert_eq!(graph[3].depends, ["work3"]);
        assert_eq!(
            graph.iter().map(|t| t.domain.as_str()).collect::<Vec<_>>(),
            ["code", "art", "test", "docs"]
        );
        assert!(
            graph[3]
                .criteria
                .iter()
                .any(|s| s == "The README includes a map")
        );
        assert!(follows(input, &graph));
        let mut wrong = graph.clone();
        wrong[2].depends.clear();
        assert!(!follows(input, &wrong));
        assert!(!follows(input, &graph[0..1]));
    }
    #[test]
    fn respects_quoted_code_and_does_not_invent_work() {
        for (s, n) in [
            ("Write `start; stop and then test` to commands.txt", 1),
            (
                "Replace \"the train; the stop\" with \"the bus\"; update labels",
                2,
            ),
            ("Change the literal 'a; b' in message.rs, then run tests", 1),
            ("Fix matrix (row; col) interpolation", 1),
            (
                "Implement a stop list and design train assets, then add a validation script",
                3,
            ),
            (
                "In repo demo change route.sh and sign.txt to say downtown",
                1,
            ),
            ("Correct 東京駅; Then document the change", 2),
            (
                "Write this snippet\n```js\nrun(); reset();\n```\nThen document it",
                2,
            ),
            ("Design tracks\nKeep its profile size under 200 KiB", 1),
        ] {
            assert_eq!(parse(s).len(), n, "{s}")
        }
    }
    #[test]
    fn inline_declaration_and_its_imports_stay_in_one_task() {
        let instruction = r#"Create tests/item.rs. Include #[path = "../src/item.rs"] mod item; and import item::Item. Check the initial count."#;
        let single = parse(instruction);
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].title, instruction);
        let separate = parse("Create tests/item.rs; and update the manual");
        assert_eq!(separate.len(), 2);
        assert_eq!(separate[1].title, "update the manual");
        let sequential = parse("Fix x; and then update y");
        assert_eq!(sequential.len(), 2);
        assert_eq!(sequential[1].depends, ["work1"]);
        let template = include_str!("../../../../examples/kithrail-regression.txt").trim();
        let graph = parse(template);
        assert_eq!(graph.len(), 1);
        assert_eq!(graph[0].title, template);
    }

    #[test]
    fn plan_must_account_for_named_files() {
        let g = parse("Fix main.rs to load a timetable");
        assert!(follows("Correct main.rs", &g));
        assert!(!follows("Correct main.rs and routes.rs", &g));
        assert!(!follows("Correct path/main.rs", &g));
    }
}

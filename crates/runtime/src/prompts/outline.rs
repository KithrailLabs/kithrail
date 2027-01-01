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

/// Ordinary clauses require at least three words before "and". A known
/// two-word project action is already complete. Recognize a second clear
/// instruction ("write a guide"), but leave nouns like "test data" alone.
/// Only the structural parser sees the boundary. Retain the signed text.
pub(crate) fn direct_title<'a>(title: &'a str, spec: &ProjectSpec) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    if !spec.plan_patterns.is_empty()
        && let Some((verb, rest)) = title.trim_start().split_once(' ')
        && let Some((noun, rest)) = rest.split_once(' ')
        && let Some((and, second)) = rest.split_once(' ')
        && and.eq_ignore_ascii_case("and")
        && action(&verb.to_ascii_lowercase())
    {
        let mut words = second.lines().next().unwrap_or_default().split_whitespace();
        let first = format!("{verb} {noun}");
        if words
            .next()
            .is_some_and(|w| action(&w.to_ascii_lowercase()))
            && words
                .next()
                .is_some_and(|w| matches!(w, "a" | "an" | "the"))
            && words
                .next()
                .is_some_and(|w| w.chars().any(char::is_alphanumeric))
            && spec
                .plan_patterns
                .iter()
                .flat_map(|p| &p.prefixes)
                .any(|prefix| prefix.eq_ignore_ascii_case(&first))
        {
            return Cow::Owned(format!("{first}\n{second}"));
        }
    }
    Cow::Borrowed(title)
}

/// A prefix can stand in for one deliverable, never for the rest of a
/// list. Treat repeated spellings like the signed graph's title check.
pub(super) fn single_request(title: &str, prefix: &str) -> bool {
    let waves = phases(title);
    let [wave] = waves.as_slice() else {
        return false;
    };
    let first = wave.steps[0].to_lowercase();
    first
        .strip_prefix(&prefix.to_lowercase())
        .is_some_and(|tail| tail.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        && wave.steps[1..]
            .iter()
            .all(|s| sentence(s).to_lowercase() == sentence(&first))
}

pub(super) fn planning_hint(title: &str) -> &'static str {
    let waves = phases(title);
    if waves.len() == 1 && waves[0].steps.len() == 1 && waves[0].checks.is_empty() {
        ""
    } else {
        " Copy each listed deliverable as a separate task title without list or sequencing markers. Keep peers in each phase independent. Each later phase requires all work from the prior phase. Copy each explicit acceptance check as its own criterion from its phase onward."
    }
}

const SPLIT: &str = "Split this request into objectives with at most 128 tasks each. Revise this objective to continue.";
const RECORD: &str = "The expanded plan is too large to save in one signed record. Revise this request into smaller objectives or reduce repeated project requirements.";

// The causal frontier has at most one tip per author in this policy epoch.
// Reserve the largest envelope before dispatch, so a concurrently arriving
// peer event cannot make an otherwise eligible automatic plan too large.
// The storage check on actual signed events, including manual plans, stands.
static PLAN_BYTES: std::sync::LazyLock<usize> = std::sync::LazyLock::new(|| {
    let key = "0".repeat(64);
    let envelope = kithrail_identity::Signed {
        value: Event {
            project: key.clone(),
            epoch: u64::MAX,
            policy: key.clone(),
            author: key.clone(),
            seq: u64::MAX,
            time: u64::MAX,
            parents: vec![key.clone(); Policy::MAX_GRANTS],
            lamport: u64::MAX,
            action: Action::Plan {
                objective: key,
                revision: u32::MAX,
                tasks: vec![],
            },
        },
        signature: kithrail_identity::encode(&[0; 64]),
    };
    let overhead = serde_json::to_vec(&envelope).expect("plan envelope").len();
    kithrail_store::MAX_RECORD.saturating_sub(overhead)
});

pub(crate) fn fits_plan_record(tasks: &[Work]) -> bool {
    // The envelope already includes the brackets of the task array.
    let mut left = PLAN_BYTES.saturating_sub(tasks.len().saturating_sub(1));
    for task in tasks {
        let Ok(bytes) = serde_json::to_vec(task) else {
            return false;
        };
        let Some(rest) = left.checked_sub(bytes.len()) else {
            return false;
        };
        left = rest;
    }
    true
}

fn environment_bytes(spec: &ProjectSpec) -> usize {
    spec.architecture.len()
        + spec
            .toolchains
            .keys()
            .map(|name| name.len() + 3)
            .sum::<usize>()
}

// Longest encodings of any classifier's permitted estimates. The real
// planner always uses its validated classification, never this preview.
fn preview() -> Classification {
    Classification {
        domain: "analysis".into(),
        difficulty: 5,
        risk: Risk::Reserved,
        seconds: u32::MAX,
    }
}

pub(crate) fn issue_problem(headline: &str, spec: &ProjectSpec) -> Option<&'static str> {
    // Only the bounded headline goes into the single task. A large tool
    // manifest is the only variable part that can approach the record cap.
    if environment_bytes(spec) < kithrail_store::MAX_RECORD / 8 {
        return None;
    }
    (!issue_plan(headline, &preview(), spec).is_ok_and(|tasks| fits_plan_record(&tasks)))
        .then_some(RECORD)
}

/// Check the same boundaries and title keys as the deterministic fallback
/// before requesting a model turn. Include any explicit checks that must be
/// added to a project pattern before reserving room for a numeric target.
pub(crate) fn outline_problem(
    title: &str,
    spec: &ProjectSpec,
    measured: bool,
) -> Option<&'static str> {
    const TARGET: &str = "Revise this objective or its project plan. Each task needs room for the numeric target alongside its other acceptance criteria.";
    let parsed = direct_title(title, spec);
    let title = parsed.as_ref();
    let environment = environment_bytes(spec);
    if !spec.plan_patterns.is_empty()
        && let Some(pattern) = matching_pattern(title, spec)
    {
        return match pattern_tasks(title, pattern, &preview(), spec) {
            Err(problem) => Some(problem),
            Ok(tasks) if measured && !Work::room_for_target(&tasks) => Some(TARGET),
            Ok(_) => None,
        };
    }
    if title.is_ascii()
        && title.len() <= MAX_PLAN_TASKS
        && !title.contains([';', '\n'])
        && environment <= 256
    {
        return None;
    }
    let waves = phases(title);
    let count = waves.iter().map(|wave| wave.steps.len()).sum::<usize>();
    if count > MAX_PLAN_TASKS {
        return Some(SPLIT);
    }
    if count * environment > *PLAN_BYTES {
        return Some(RECORD);
    }
    // phases removes ASCII duplicates. Use the exact fallback for possible
    // title collisions, long criteria or a potentially full record. Each
    // task has under 4 KiB of fixed fields and dependency keys. Text can
    // repeat in the title, evidence and checks, with up to 6x JSON escaping.
    let bound = count * (4096 + 6 * (3 * title.len() + environment));
    if title.len() > Work::MAX_CRITERION_BYTES
        || !title.is_ascii()
        || waves.iter().map(|wave| wave.checks.len()).sum::<usize>() >= Work::MAX_CRITERIA - 2
        || bound > *PLAN_BYTES
    {
        match build(waves, &preview(), spec) {
            Err(problem) => return Some(problem),
            Ok(tasks) if measured && !Work::room_for_target(&tasks) => return Some(TARGET),
            Ok(tasks) if !fits_plan_record(&tasks) => return Some(RECORD),
            Ok(_) => {}
        }
    }
    None
}

pub(super) fn tasks(title: &str, c: &Classification, spec: &ProjectSpec) -> Result<Vec<Work>> {
    build(phases(&direct_title(title, spec)), c, spec).map_err(anyhow::Error::msg)
}

fn add_check(criteria: &mut Vec<String>, check: &str, capacity: usize) -> Result<(), &'static str> {
    if check.len() > Work::MAX_CRITERION_BYTES {
        return Err(
            "Revise this objective. Each acceptance criterion must fit within 2,048 UTF-8 bytes. Split longer criteria into shorter ones.",
        );
    }
    if criteria.iter().any(|s| s == check) {
        return Ok(());
    }
    if criteria.len() >= capacity {
        return Err(
            "Revise this objective. Split its acceptance criteria across smaller objectives so the requested evidence and required checks fit on each task.",
        );
    }
    criteria.push(check.to_owned());
    Ok(())
}

/// A single requested deliverable can have several terminal project tasks.
/// Bind the user's checks to every final result, just as follows() requires
/// for a model decomposition. Never replace signed checks to make room.
pub(super) fn pattern_tasks(
    title: &str,
    pattern: &PlanPattern,
    c: &Classification,
    spec: &ProjectSpec,
) -> Result<Vec<Work>, &'static str> {
    if environment_bytes(spec) * pattern.tasks.len() > *PLAN_BYTES {
        return Err(RECORD);
    }
    let parsed = direct_title(title, spec);
    let waves = phases(&parsed);
    let dependencies: BTreeSet<_> = pattern
        .tasks
        .iter()
        .flat_map(|task| task.depends.iter().map(String::as_str))
        .collect();
    let mut tasks = pattern.tasks.clone();
    for task in &mut tasks {
        if !dependencies.contains(task.key.as_str()) {
            for check in &waves[0].checks {
                add_check(&mut task.criteria, check, Work::MAX_CRITERIA)?;
            }
        }
        task.risk = task_risk(task.risk.max(c.risk), &task.title, &task.criteria);
        spec.apply_minima(&mut task.needs);
    }
    check_plan(&tasks).map_err(|_| "Review the project plan before continuing.")?;
    if !fits_plan_record(&tasks) {
        return Err(RECORD);
    }
    Ok(tasks)
}

fn build(
    phases: Vec<Phase<'_>>,
    c: &Classification,
    spec: &ProjectSpec,
) -> Result<Vec<Work>, &'static str> {
    const REQUIRED: &str =
        "All required project checks succeed on the resulting combined snapshot.";
    let require_checks = !spec.checks.is_empty();
    let capacity = Work::MAX_CRITERIA - usize::from(require_checks);
    let split = phases.len() > 1 || phases[0].steps.len() > 1;
    let mut tasks = vec![];
    let mut depends = vec![];
    let mut checks = vec![];
    for phase in phases {
        let mut wave = vec![];
        for item in phase.steps {
            if tasks.len() >= MAX_PLAN_TASKS {
                return Err(SPLIT);
            }
            let key = format!("work{}", tasks.len() + 1);
            let title = short(item, Work::MAX_TITLE_BYTES);
            let mut criteria = vec![format!(
                "Demonstrate the requested outcome for “{}” with reproducible evidence.",
                short(item, 1900)
            )];
            for check in phase.checks.iter().chain(&checks) {
                if !require_checks || *check != REQUIRED {
                    add_check(&mut criteria, check, capacity)?;
                }
            }
            if require_checks {
                criteria.push(REQUIRED.into())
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
    check_plan(&tasks).map_err(|_| "Revise this objective so each task has a distinct short title. Two titles match after shortening or ignoring case.")?;
    Ok(tasks)
}

fn sentence(text: &str) -> &str {
    let text = text.trim();
    text.strip_suffix('.').unwrap_or(text).trim_end()
}

// Accept list formatting, sentence punctuation and capitalized action
// verbs. Keep identifiers, paths, numbers and qualifiers case-sensitive.
fn step_key(item: &str) -> (String, &str) {
    let text = sentence(item);
    if let Some((verb, subject)) = text.split_once(char::is_whitespace) {
        let verb = verb.to_ascii_lowercase();
        if action(&verb) {
            return (verb, subject.trim_start());
        }
    }
    (String::new(), text)
}

fn carries(task: &Work, required: &BTreeSet<&str>) -> bool {
    required.len() <= task.criteria.len()
        && required
            .iter()
            .all(|check| task.criteria.iter().any(|c| sentence(c) == *check))
}

/// Verify actual precedence, including indirect connections through extra
/// preparatory tasks. Unrelated tasks at the right depth cannot substitute
/// for one of the named prerequisites.
fn respects_phases(waves: &[Phase<'_>], tasks: &[Work], before: &[u128]) -> bool {
    let split = waves.len() > 1 || waves[0].steps.len() > 1;
    let mut required = BTreeSet::new();
    if split {
        let mut positions = std::collections::BTreeMap::new();
        for (i, task) in tasks.iter().enumerate() {
            positions
                .entry(step_key(sequential(&task.title).0))
                .and_modify(|index| *index = None)
                .or_insert(Some(i));
        }
        let mut earlier = 0u128;
        for wave in waves {
            required.extend(wave.checks.iter().map(|check| sentence(check)));
            let mut current = 0u128;
            let mut parents = 0u128;
            for step in &wave.steps {
                let Some(&Some(i)) = positions.get(&step_key(step)) else {
                    return false;
                };
                let bit = 1u128 << i;
                if (earlier | current) & bit != 0
                    || before[i] & earlier != earlier
                    || !carries(&tasks[i], &required)
                {
                    return false;
                }
                current |= bit;
                parents |= before[i];
            }
            if current & parents != 0 {
                return false;
            }
            earlier |= current;
        }
    } else {
        // A broad objective can still decompose freely. Keep its checks on
        // each final result, without requiring them on preparatory work.
        required.extend(waves[0].checks.iter().map(|check| sentence(check)));
    }
    let intermediate = before.iter().fold(0u128, |all, bits| all | bits);
    tasks
        .iter()
        .enumerate()
        .all(|(i, task)| intermediate & (1u128 << i) != 0 || carries(task, &required))
}

/// A model is allowed to expand a broad objective. Do not let it omit an
/// explicit set of independent deliverables, erase an ordering constraint or
/// substitute a different file. Full validation of behavior happens in-guest.
pub(super) fn follows(title: &str, tasks: &[Work]) -> bool {
    let Ok(before) = parallel::ancestors(tasks) else {
        return false;
    };
    let waves = phases(title);
    if tasks.len() < waves.iter().map(|w| w.steps.len()).sum::<usize>()
        || !respects_phases(&waves, tasks, &before)
    {
        return false;
    }
    if !title.contains('.') {
        return true;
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
    fn repeated_checks_must_fit_one_signed_record_after_json_escaping() {
        let spec = ProjectSpec::observe("Example", "Provide a timetable");
        let mut title = (1..=100)
            .map(|i| format!("Add stop {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        title.push_str("\nAcceptance criteria:");
        for i in 1..=4 {
            title.push_str(&format!("\nCheck {i} {} end", "\t".repeat(1000)));
            if i < 3 {
                continue;
            }
            assert!(title.len() <= 16384);
            let graph = tasks(&title, &preview(), &spec).unwrap();
            assert_eq!(graph.len(), 100);
            let bytes = serde_json::to_vec(&graph).unwrap().len();
            if i == 3 {
                assert!(bytes < *PLAN_BYTES);
                assert!(fits_plan_record(&graph));
                assert_eq!(outline_problem(&title, &spec, false), None);
            } else {
                assert!(bytes > kithrail_store::MAX_RECORD);
                assert!(!fits_plan_record(&graph));
                assert_eq!(outline_problem(&title, &spec, false), Some(RECORD));
            }
        }
    }
    #[test]
    fn explicit_checks_are_never_cut_or_dropped_to_fit_a_plan() {
        let plain = ProjectSpec::observe("Example", "Provide a timetable");
        let checked = kithrail_project::example().unwrap().0;
        let request = |n: usize| {
            let mut title = String::from("Add a station\nAcceptance criteria:");
            for i in 1..=n {
                title.push_str(&format!("\nStop {i} has a timetable"));
            }
            title
        };
        for (spec, count) in [(&plain, 31), (&checked, 30)] {
            let full = request(count);
            let with_duplicate = format!("{full}\nStop 1 has a timetable");
            assert!(outline_problem(&with_duplicate, spec, false).is_none());
            let graph = tasks(&with_duplicate, &rules(&full), spec).unwrap();
            assert_eq!(graph[0].criteria.len(), Work::MAX_CRITERIA);
            assert!(
                graph[0]
                    .criteria
                    .contains(&format!("Stop {count} has a timetable"))
            );
            let excess = request(count + 1);
            assert!(
                outline_problem(&excess, spec, false)
                    .unwrap()
                    .contains("acceptance criteria")
            );
            assert!(tasks(&excess, &rules(&excess), spec).is_err());
        }
        let exact = "é".repeat(Work::MAX_CRITERION_BYTES / 2);
        let title = format!("Add a station\nAcceptance criteria:\n{exact}");
        assert!(outline_problem(&title, &checked, false).is_none());
        assert_eq!(parse(&title)[0].criteria[1], exact);
        let long = format!("{title}!");
        assert!(
            outline_problem(&long, &checked, false)
                .unwrap()
                .contains("2,048")
        );
        assert!(tasks(&long, &rules(&long), &checked).is_err());
    }
    #[test]
    fn template_checks_share_target_criterion_and_signed_record_limits() -> Result<()> {
        let mut spec = ProjectSpec::observe("Example", "Provide a timetable");
        let mut template = parse("Draw a station\nThen test the track");
        template[1].criteria = (1..Work::MAX_CRITERIA)
            .map(|i| format!("Test route {i}"))
            .collect();
        spec.plan_patterns.push(PlanPattern {
            prefixes: vec!["Add trains".into()],
            reason: "Use the project route exercise for rail changes.".into(),
            tasks: template,
        });
        spec.check()?;
        let title = "Add trains\nAcceptance: Test route 1\nTest route 32";
        let full = rule_plan(title, &rules(title), &spec)?;
        assert_eq!(full[1].criteria.len(), Work::MAX_CRITERIA);
        assert!(outline_problem(title, &spec, false).is_none());
        assert!(
            outline_problem(title, &spec, true)
                .unwrap()
                .contains("numeric target")
        );
        let extra = format!("{title}\nTest route 33");
        assert!(
            outline_problem(&extra, &spec, false)
                .unwrap()
                .contains("acceptance criteria")
        );
        assert!(rule_plan(&extra, &rules(&extra), &spec).is_err());
        let long = format!("Add trains\nAcceptance: {}!", "é".repeat(1024));
        assert!(
            outline_problem(&long, &spec, false)
                .unwrap()
                .contains("2,048")
        );
        assert!(rule_plan(&long, &rules(&long), &spec).is_err());

        let many = (1..=100)
            .map(|i| format!("Build station {i}"))
            .collect::<Vec<_>>()
            .join("\n");
        spec.plan_patterns[0].tasks = parse(&many);
        spec.check()?;
        let mut request = String::from("Add trains\nAcceptance criteria:");
        for i in 1..=4 {
            request.push_str(&format!("\nCheck {i} {} end", "\t".repeat(1000)));
        }
        assert_eq!(outline_problem(&request, &spec, false), Some(RECORD));
        assert!(rule_plan(&request, &rules(&request), &spec).is_err());
        Ok(())
    }

    #[test]
    fn planning_preflight_matches_title_keys_and_respects_project_patterns() {
        let mut spec = ProjectSpec::observe("Example", "Provide a timetable");
        let prefix = "a".repeat(Work::MAX_TITLE_BYTES);
        let clipped = format!("{prefix} north\n{prefix} south");
        for title in ["Add Éclair\nAdd éclair", &clipped] {
            assert!(tasks(title, &rules(title), &spec).is_err());
            assert!(
                outline_problem(title, &spec, false)
                    .unwrap()
                    .contains("distinct")
            );
        }
        assert!(outline_problem("Add Éclair\nAdd station", &spec, false).is_none());
        assert!(outline_problem(&format!("{prefix} north"), &spec, false).is_none());
        let title = "Add Éclair\nAdd éclair";
        spec.plan_patterns.push(PlanPattern {
            prefixes: vec!["Add Éclair".into()],
            reason: "Use the approved project breakdown for adding this station.".into(),
            tasks: parse("Add a station"),
        });
        assert!(outline_problem(title, &spec, true).is_none());
        spec.plan_patterns[0].tasks[0].criteria =
            vec!["Check the route.".into(); Work::MAX_CRITERIA];
        assert!(outline_problem(title, &spec, false).is_none());
        assert!(
            outline_problem(title, &spec, true)
                .unwrap()
                .contains("numeric target")
        );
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
        let mut missing = graph.clone();
        missing[2].depends.pop();
        assert!(!follows(input, &missing));
        let mut unchecked = graph.clone();
        unchecked[3]
            .criteria
            .retain(|s| s != "The README includes a map");
        assert!(!follows(input, &unchecked));
        unchecked[1]
            .criteria
            .push("The README includes a map".into());
        assert!(!follows(input, &unchecked));
    }

    #[test]
    fn independent_steps_can_use_transitive_joins_and_extra_preparation() {
        let input = "Add a timetable\nWrite a route guide\nThen update the manual";
        let mut graph = parse(input);
        let mut prepare = parse("Collect the source data").remove(0);
        prepare.key = "data".into();
        let mut join = parse("Combine the two drafts").remove(0);
        join.key = "combined".into();
        join.depends = vec!["work1".into(), "work2".into()];
        graph[0].depends.push("data".into());
        graph[2].depends = vec!["combined".into()];
        graph.swap(0, 1);
        graph.insert(1, prepare);
        graph.insert(3, join);
        graph[4].title = "Update the manual.".into();
        assert!(follows(input, &graph));

        // A parallel task is allowed to start at a different depth. It
        // cannot depend on its sibling, even indirectly through preparation.
        let mut serial = graph.clone();
        serial[1].depends.push("work2".into());
        assert!(!follows(input, &serial));
        let mut unrelated = graph.clone();
        unrelated[3].depends[1] = "data".into();
        assert!(!follows(input, &unrelated));
        graph[2].title = "Add a station map".into();
        assert!(!follows(input, &graph));
    }

    #[test]
    fn explicit_checks_apply_from_their_phase_to_the_combined_result() {
        let input = "Write a timetable\nKeep the route names\nThen translate the timetable\nDone when: All stops are listed";
        let mut graph = parse(input);
        assert!(follows(input, &graph));
        graph[1].criteria.retain(|s| s != "Keep the route names");
        assert!(!follows(input, &graph));
        graph[1].criteria.push("Do not keep the route names".into());
        assert!(!follows(input, &graph));

        let broad = "Prepare passenger information\nConstraints: Do not invent prices.";
        let mut parts = parse("Write the map\nWrite the guide\nThen assemble the packet");
        parts[0].criteria.push("Do not invent prices.".into());
        assert!(!follows(broad, &parts));
        parts[2].criteria.push("Do not invent prices".into());
        assert!(follows(broad, &parts));
    }

    #[test]
    fn prerequisite_masks_cover_the_full_plan_limit() {
        let mut lines: Vec<_> = (1..MAX_PLAN_TASKS)
            .map(|i| format!("Add stop {i}"))
            .collect();
        lines.push("Then print the final timetable".into());
        let input = lines.join("\n");
        let mut graph = parse(&input);
        assert_eq!(graph.len(), MAX_PLAN_TASKS);
        assert!(follows(&input, &graph));
        graph.last_mut().unwrap().depends.pop();
        assert!(!follows(&input, &graph));
        graph.push(graph[0].clone());
        assert!(parallel::ancestors(&graph).is_err());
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

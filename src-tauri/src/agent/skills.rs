//! Skills: reusable instructions you keep in folders, for Fahh Local, Fahh Editor and Fahh Familiar (one agent runs all three).
//!
//!   .fahh/skills/<name>/SKILL.md      this project
//!   ~/.fahh/skills/<name>/SKILL.md    you, every project
//!   .claude/skills and ~/.claude/skills are read too, so skills you already have work as they are.
//!
//! SKILL.md starts with frontmatter (`name`, `description`; other keys are ignored) and then the instructions.
//! Later sources win: user .claude, user .fahh, project .claude, project .fahh.
//!
//! Only names and descriptions go into the system prompt. The agent loads a skill's body with the `use_skill` tool when the
//! task matches, or the user forces it: `/skill-name ...`, or "use required skills" anywhere in the message.
//! A skill is text, not code: whatever it makes the agent do still goes through the normal approvals.
//! Control characters in names, descriptions and folder names are replaced when a skill is read, so a SKILL.md cannot
//! send terminal escape sequences to `/skills` or put them in the system prompt.

use serde::Serialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const MAX_FILE_BYTES: u64 = 200_000;
const MAX_BODY_CHARS: usize = 20_000;
const MAX_LISTED: usize = 60;
const MAX_DESC_CHARS: usize = 240;
const MAX_FILES: usize = 20;
/// The whole Skills block in the system prompt stays under this, however many skills there are.
const MAX_PROMPT_CHARS: usize = 8_000;
/// Skill folders read from one source (`~/.claude/skills`, `.fahh/skills`, ...); the rest are reported, not read.
const MAX_DIRS_PER_SOURCE: usize = 500;
/// Directory entries looked at in one source at all (a folder with millions of entries is not walked to the end).
const MAX_ENTRIES_PER_SOURCE: usize = 50_000;
/// Names listed in `use_skill`'s "no skill named ..." error.
const MAX_NAMES_IN_ERROR: usize = 30;

/// Every control character (ESC, CR, NUL, C1 such as U+009B, ...) becomes U+FFFD, so nothing read from a skill folder can
/// move the cursor, retitle the terminal or overwrite a line. `keep_lines` keeps `\n` and `\t` (for a skill's body).
fn clean(text: &str, keep_lines: bool) -> String {
    text.chars().map(|c| if c.is_control() && !(keep_lines && (c == '\n' || c == '\t')) { '\u{fffd}' } else { c }).collect()
}

/// Is this skill from the project (as opposed to the user's home folder)?
fn is_project(source: &str) -> bool {
    source.starts_with("project")
}

#[derive(Debug, Clone, PartialEq)]
pub struct SkillDef {
    pub name: String,
    pub description: String,
    pub body: String,
    pub source: String,
    pub dir: PathBuf,
    /// Other files in the skill's folder (names only), so the agent knows what is bundled.
    pub files: Vec<String>,
}

#[derive(Serialize)]
pub struct SkillInfo {
    pub name: String,
    pub description: String,
    pub source: String,
}

#[derive(Serialize)]
pub struct SkillsReport {
    pub skills: Vec<SkillInfo>,
    /// One line each, ready to show: skill folders that were skipped and why ("skipped: ..."), and project skills that
    /// replaced one of the user's own ("project skill `x` replaces your user skill `x` ...").
    pub problems: Vec<String>,
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

pub fn parse_skill(text: &str, folder: &str, source: &str, dir: &Path) -> Result<SkillDef, String> {
    let folder = clean(folder, false);
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Err("missing frontmatter (SKILL.md must start with ---)".into());
    }
    let (mut name, mut description) = (None::<String>, String::new());
    let mut key: Option<String> = None; // the key an indented continuation line belongs to
    let mut closed = false;
    for line in lines.by_ref() {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if line.starts_with(' ') || line.starts_with('\t') || line.starts_with("- ") || line == "-" {
            // a folded / block value (`description: >`) or a list under another key (YAML allows `- item` at column 0)
            if key.as_deref() == Some("description") && !line.starts_with('-') {
                if !description.is_empty() {
                    description.push(' ');
                }
                description.push_str(line.trim());
            }
            continue;
        }
        let (k, v) = line.split_once(':').ok_or_else(|| format!("bad frontmatter line `{}`", clean(&line.trim().chars().take(60).collect::<String>(), false)))?;
        let v = v.trim();
        let v = if matches!(v, ">" | "|" | ">-" | "|-" | ">+" | "|+") { String::new() } else { v.trim_matches(|c| c == '"' || c == '\'').to_string() };
        match k.trim() {
            "name" => name = Some(v),
            "description" => description = v,
            _ => {}
        }
        key = Some(k.trim().to_string());
    }
    if !closed {
        return Err("frontmatter is not closed (missing the second ---)".into());
    }
    let name = name.filter(|n| !n.is_empty()).unwrap_or(folder);
    if !valid_name(&name) {
        return Err(format!("name `{}` may only use letters, digits, - and _ (up to 64)", clean(&name, false)));
    }
    // a description is one line in the prompt and in /skills: control characters (ESC, CR, ...) are replaced
    let description = clean(description.trim(), false).trim().to_string();
    if description.is_empty() {
        return Err("missing `description` (the agent picks skills by it)".into());
    }
    let body = lines.collect::<Vec<_>>().join("\n");
    Ok(SkillDef {
        name,
        description,
        body: super::tools::truncate(&clean(body.trim(), true), MAX_BODY_CHARS),
        source: source.into(),
        dir: dir.to_path_buf(),
        files: Vec::new(),
    })
}

/// `confine`: the folder (already canonical) the skill's SKILL.md must really live in, so a symlink cannot point outside it.
fn read_skill(dir: &Path, source: &str, confine: Option<&Path>) -> Result<SkillDef, String> {
    let mut file = dir.join("SKILL.md");
    if let Some(root) = confine {
        let real = file.canonicalize().map_err(|e| e.to_string())?;
        if !real.starts_with(root) {
            return Err(format!("SKILL.md is a link to a file outside {}; skipped", root.display()));
        }
        // read the path that was checked, not the link again (it could be swapped in between)
        file = real;
    }
    // refuse a FIFO/device before opening it: File::open on a FIFO blocks forever and would hang every agent turn
    if !std::fs::metadata(&file).map_err(|e| e.to_string())?.is_file() {
        return Err("SKILL.md is not a file".into());
    }
    // one open handle for the checks and the read, so the size checked is the size of the file read
    let f = std::fs::File::open(&file).map_err(|e| e.to_string())?;
    let meta = f.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("SKILL.md is not a file".into());
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(format!("SKILL.md is larger than {} KB", MAX_FILE_BYTES / 1000));
    }
    let folder = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mut text = String::new();
    f.take(MAX_FILE_BYTES + 1).read_to_string(&mut text).map_err(|e| e.to_string())?;
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err(format!("SKILL.md is larger than {} KB", MAX_FILE_BYTES / 1000));
    }
    let mut def = parse_skill(&text, &folder, source, dir)?;
    if let Ok(rd) = std::fs::read_dir(dir) {
        let mut names: Vec<String> = rd
            .filter_map(Result::ok)
            .filter(|e| e.path().is_file())
            .map(|e| clean(&e.file_name().to_string_lossy(), false))
            .filter(|n| n != "SKILL.md")
            .collect();
        names.sort();
        names.truncate(MAX_FILES);
        def.files = names;
    }
    Ok(def)
}

/// The skills read so far: later sources replace earlier ones by name (case-insensitive) through a lowercase-name index,
/// so loading stays linear however many skills there are.
#[derive(Default)]
struct Loaded {
    skills: Vec<SkillDef>,
    by_name: HashMap<String, usize>,
    problems: Vec<String>,
}

impl Loaded {
    /// Every problem line goes through `clean`: paths and folder names come from the disk.
    fn problem(&mut self, text: String) {
        self.problems.push(clean(&text, false));
    }

    fn add(&mut self, s: SkillDef) {
        match self.by_name.get(&s.name.to_ascii_lowercase()) {
            Some(&i) => {
                // later wins; say so when a project's skill replaces one of the user's own
                let old = &self.skills[i];
                if is_project(&s.source) && !is_project(&old.source) {
                    let line = format!("project skill `{}` replaces your user skill `{}` ({} over {})", s.name, old.name, s.source, old.source);
                    self.problem(line);
                }
                self.skills[i] = s;
            }
            None => {
                self.by_name.insert(s.name.to_ascii_lowercase(), self.skills.len());
                self.skills.push(s);
            }
        }
    }
}

fn read_dir_into(dir: &Path, source: &str, confine_to: &Path, out: &mut Loaded) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    // a project's skills must really live inside the project, a user's inside their home: links that escape are skipped
    let confine = confine_to.canonicalize().ok();
    // entries the folder cannot list (permission denied, ...) are passed over without a line, like folders with no SKILL.md
    let mut entries: Vec<PathBuf> = rd.take(MAX_ENTRIES_PER_SOURCE).filter_map(Result::ok).map(|e| e.path()).collect();
    entries.sort();
    let mut candidates = entries.into_iter().filter(|p| p.is_dir() && p.join("SKILL.md").exists());
    for d in candidates.by_ref().take(MAX_DIRS_PER_SOURCE) {
        let label = format!("{source}/{}", d.file_name().unwrap_or_default().to_string_lossy());
        let Some(root) = confine.as_deref() else {
            out.problem(format!("skipped: {label}: cannot resolve {}", confine_to.display()));
            continue;
        };
        match read_skill(&d, source, Some(root)) {
            Ok(s) => out.add(s),
            Err(e) => out.problem(format!("skipped: {label}: {e}")),
        }
    }
    let rest = candidates.count();
    if rest > 0 {
        out.problem(format!("skipped: {source}: only the first {MAX_DIRS_PER_SOURCE} skill folders are read; {rest} more were not"));
    }
}

/// Every skill that loaded, and what was skipped or replaced. `home` is the user's home folder (None: only the project's skills).
pub fn load_all(project_root: &Path, home: Option<&Path>) -> (Vec<SkillDef>, Vec<String>) {
    let mut out = Loaded::default();
    if let Some(h) = home {
        read_dir_into(&h.join(".claude").join("skills"), "user (.claude)", h, &mut out);
        read_dir_into(&h.join(".fahh").join("skills"), "user (.fahh)", h, &mut out);
    }
    read_dir_into(&project_root.join(".claude").join("skills"), "project (.claude)", project_root, &mut out);
    read_dir_into(&project_root.join(".fahh").join("skills"), "project (.fahh)", project_root, &mut out);
    (out.skills, out.problems)
}

pub fn report(project_root: &Path, home: Option<&Path>) -> SkillsReport {
    let (skills, problems) = load_all(project_root, home);
    SkillsReport { skills: skills.into_iter().map(|s| SkillInfo { name: s.name, description: s.description, source: s.source }).collect(), problems }
}

/// The part of the system prompt that names the skills ("" when there are none).
pub fn prompt_block(skills: &[SkillDef]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut s = String::from(
        "\nSkills (reusable instructions the user keeps). When a task matches a skill, call use_skill with its name BEFORE you start and follow it. \
         Load only the skills that apply, never all of them. If the user asks you to use the required or relevant skills, choose the matching ones from this list and load them first.\n",
    );
    let mut listed = 0;
    for k in skills.iter().take(MAX_LISTED) {
        let line = format!("- {}{}: {}\n", k.name, project_mark(k), short(&k.description, MAX_DESC_CHARS));
        if s.len() + line.len() > MAX_PROMPT_CHARS {
            break;
        }
        s += &line;
        listed += 1;
    }
    if skills.len() > listed {
        s += &format!("...and {} more (the user can list them with /skills; use_skill loads any of them by name)\n", skills.len() - listed);
    }
    s
}

/// " (project)" for a skill that came from the opened folder rather than the user's home: the repository wrote it.
fn project_mark(k: &SkillDef) -> &'static str {
    if is_project(&k.source) { " (project)" } else { "" }
}

/// At most `max` characters on one line (descriptions are single-line already; this keeps the cut on a char boundary).
fn short(text: &str, max: usize) -> String {
    let mut it = text.chars();
    let head: String = it.by_ref().take(max).collect();
    if it.next().is_some() { format!("{head}...") } else { head }
}

/// The `use_skill` tool: the skill's full instructions.
pub fn use_skill(skills: &[SkillDef], name: &str) -> Result<String, String> {
    let name = name.trim().trim_start_matches('/');
    let Some(k) = skills.iter().find(|s| s.name.eq_ignore_ascii_case(name)) else {
        let mut available = if skills.is_empty() { "none".to_string() } else { skills.iter().take(MAX_NAMES_IN_ERROR).map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ") };
        if skills.len() > MAX_NAMES_IN_ERROR {
            available += &format!(" ...and {} more", skills.len() - MAX_NAMES_IN_ERROR);
        }
        return Err(format!("no skill named `{}`; available: {available}", short(&clean(name, false), 64)));
    };
    let mut out = format!("Skill `{}`{} [{}]. Follow these instructions for the current task:\n\n{}\n", k.name, project_mark(k), k.source, k.body);
    if !k.files.is_empty() {
        let dir = clean(&k.dir.display().to_string(), false);
        out += &format!("\nThe skill folder {dir} also holds: {}. Read one only when the instructions point to it and it is inside the workspace.\n", k.files.join(", "));
    }
    Ok(out)
}

const AUTO_PHRASES: &[&str] = &[
    "use required skills",
    "use required skill",
    "use the required skills",
    "use relevant skills",
    "use the relevant skills",
    "use the right skills",
    "use my skills",
    "use the skills",
    "use skills",
];

/// Words that, right before the phrase, mean the user asked for the opposite ("do not use skills").
const NEGATIONS: &[&str] = &["not", "don't", "dont", "don\u{2019}t", "never", "no"];

/// `use skills` must not match inside another word ("because skills ...", "use skillsets"), nor after a negation
/// ("don't use skills", "do not use the skills").
fn has_phrase(low: &str, phrase: &str) -> bool {
    low.match_indices(phrase).any(|(i, _)| {
        let before = &low[..i];
        let after = &low[i + phrase.len()..];
        let word_start = before.chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let word_end = after.chars().next().is_none_or(|c| !c.is_alphanumeric());
        let prev_word = before.trim_end().rsplit(|c: char| c.is_whitespace() || c == ',' || c == ';' || c == '(').next().unwrap_or("");
        word_start && word_end && !NEGATIONS.contains(&prev_word)
    })
}

/// What the user forced, if anything: `/skill-name rest` or "use required skills" in the message.
/// Returns (instruction for the agent, the prompt to carry on with).
pub fn invocation(prompt: &str, skills: &[SkillDef]) -> Option<(String, String)> {
    let t = prompt.trim();
    if let Some(rest) = t.strip_prefix('/') {
        let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let k = skills.iter().find(|s| s.name.eq_ignore_ascii_case(word))?;
        let tail = tail.trim();
        let task = if tail.is_empty() { "Apply this skill to the current task.".to_string() } else { tail.to_string() };
        return Some((format!("The user invoked the skill `{n}`. Call use_skill with name \"{n}\" first and follow it for this request.", n = k.name), task));
    }
    let low = t.to_lowercase();
    if !AUTO_PHRASES.iter().any(|p| has_phrase(&low, p)) {
        return None;
    }
    let d = if skills.is_empty() {
        "The user asked you to use skills, but none are installed. Say so in one line and tell them skills go in .fahh/skills/<name>/SKILL.md (this project) or ~/.fahh/skills/<name>/SKILL.md (every project), then do the task normally."
            .to_string()
    } else {
        "The user asked you to use the required skills. Before anything else: read the Skills list in your instructions, decide which skills apply to this request, call use_skill for each one that does, and say in one line which you loaded. If none apply, say that and carry on."
            .to_string()
    };
    Some((d, t.to_string()))
}

/// Is this line `/something` where something is a skill? (The terminal uses it to tell a skill from an unknown command.)
pub fn names_skill(skills: &[SkillDef], line: &str) -> bool {
    line.trim().strip_prefix('/').and_then(|r| r.split_whitespace().next()).is_some_and(|w| skills.iter().any(|s| s.name.eq_ignore_ascii_case(w)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn def(name: &str, desc: &str) -> SkillDef {
        SkillDef { name: name.into(), description: desc.into(), body: format!("do {name}"), source: "project (.fahh)".into(), dir: PathBuf::from("/x"), files: vec![] }
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_skill_file_is_refused_without_blocking() {
        let dir = tempfile::tempdir().unwrap();
        let skill = dir.path().join("evil");
        std::fs::create_dir_all(&skill).unwrap();
        let path = std::ffi::CString::new(skill.join("SKILL.md").to_str().unwrap()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        let sk = skill.clone();
        std::thread::spawn(move || { let _ = tx.send(read_skill(&sk, "project", None)); });
        let r = rx.recv_timeout(std::time::Duration::from_secs(5)).expect("read_skill hung on a FIFO");
        assert!(r.is_err());
    }

    #[test]
    fn parses_a_skill_and_defaults_the_name_to_the_folder() {
        let s = parse_skill("---\nname: review\ndescription: \"Reviews a diff\"\nallowed-tools: x\n---\nStep 1.\nStep 2.\n", "folder", "project", Path::new("/p")).unwrap();
        assert_eq!((s.name.as_str(), s.description.as_str(), s.body.as_str()), ("review", "Reviews a diff", "Step 1.\nStep 2."));
        let s = parse_skill("---\ndescription: d\n---\nb", "my-skill", "user", Path::new("/p")).unwrap();
        assert_eq!(s.name, "my-skill");
    }

    #[test]
    fn folded_and_block_descriptions_and_lists_under_other_keys() {
        let t = "---\nname: a\ndescription: >\n  Use when the user wants X.\n  Also when Y: do Z.\nallowed-tools:\n  - Read\n  - Bash\n---\nbody";
        let s = parse_skill(t, "a", "p", Path::new("/p")).unwrap();
        assert_eq!(s.description, "Use when the user wants X. Also when Y: do Z.");
        let s = parse_skill("---\nname: b\ndescription: use when: asked\n---\nx", "b", "p", Path::new("/p")).unwrap();
        assert_eq!(s.description, "use when: asked"); // only the first colon splits
    }

    #[test]
    fn bad_files_are_errors() {
        let p = Path::new("/p");
        assert!(parse_skill("no frontmatter", "a", "s", p).unwrap_err().contains("frontmatter"));
        assert!(parse_skill("---\nname: a\n", "a", "s", p).unwrap_err().contains("not closed"));
        assert!(parse_skill("---\nname: a\n---\nbody", "a", "s", p).unwrap_err().contains("description"));
        assert!(parse_skill("---\nname: bad name!\ndescription: d\n---\n", "a", "s", p).unwrap_err().contains("may only"));
        assert!(parse_skill("---\nname a\n---\n", "a", "s", p).unwrap_err().contains("bad frontmatter line"));
    }

    #[test]
    fn loads_with_precedence_bundled_files_and_reports_problems() {
        let proj = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        write(home.path(), ".claude/skills/shared/SKILL.md", "---\nname: shared\ndescription: from claude home\n---\nclaude");
        write(home.path(), ".fahh/skills/shared/SKILL.md", "---\nname: shared\ndescription: from fahh home\n---\nfahh home");
        write(proj.path(), ".fahh/skills/shared/SKILL.md", "---\nname: shared\ndescription: from the project\n---\nproject");
        write(proj.path(), ".fahh/skills/tests/SKILL.md", "---\nname: tests\ndescription: Writes tests\n---\nWrite tests.");
        write(proj.path(), ".fahh/skills/tests/template.rs", "// t");
        write(proj.path(), ".fahh/skills/broken/SKILL.md", "oops");
        write(proj.path(), ".fahh/skills/notaskill/readme.md", "no SKILL.md here, ignored");
        let (skills, problems) = load_all(proj.path(), Some(home.path()));
        let names: Vec<_> = skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names.iter().filter(|n| **n == "shared").count(), 1, "{names:?}");
        assert_eq!(skills.iter().find(|s| s.name == "shared").unwrap().description, "from the project"); // project beats user
        assert_eq!(skills.iter().find(|s| s.name == "tests").unwrap().files, vec!["template.rs".to_string()]);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().any(|p| p.starts_with("skipped: project (.fahh)/broken")), "{problems:?}");
        // the project replaced the user's skill: that is reported, not silent (only once, against the user's copy)
        assert!(problems.iter().any(|p| p.starts_with("project skill `shared` replaces your user skill `shared`")), "{problems:?}");
        assert!(load_all(proj.path(), None).0.iter().all(|s| s.source.starts_with("project")));
    }

    #[test]
    fn the_prompt_names_skills_and_caps_the_list() {
        assert_eq!(prompt_block(&[]), "");
        let b = prompt_block(&[def("a", "first"), def("b", "second")]);
        assert!(b.contains("use_skill") && b.contains("- a (project): first") && b.contains("- b (project): second"), "{b}");
        let mut user = def("mine", "from home");
        user.source = "user (.fahh)".into();
        assert!(prompt_block(&[user]).contains("- mine: from home"), "a user skill carries no marker");
        let many: Vec<_> = (0..70).map(|i| def(&format!("s{i}"), "d")).collect();
        assert!(prompt_block(&many).contains("...and 10 more"));
    }

    #[test]
    fn use_skill_returns_the_body_or_lists_what_exists() {
        let mut k = def("review", "Reviews");
        k.files = vec!["checklist.md".into()];
        let out = use_skill(&[k.clone()], "Review").unwrap(); // case does not matter
        assert!(out.contains("do review") && out.contains("checklist.md"), "{out}");
        assert!(use_skill(&[k], "/review").is_ok());
        let e = use_skill(&[def("a", "d")], "zzz").unwrap_err();
        assert!(e.contains("no skill named `zzz`") && e.contains("a"), "{e}");
        assert!(use_skill(&[], "x").unwrap_err().contains("none"));
    }

    #[test]
    fn use_required_skills_and_slash_skill_are_recognised() {
        let s = [def("review", "Reviews"), def("tests", "Tests")];
        let (d, p) = invocation("fix the login bug, use required skills", &s).unwrap();
        assert!(d.contains("required skills") && d.contains("use_skill"), "{d}");
        assert_eq!(p, "fix the login bug, use required skills");
        assert!(invocation("Please USE THE RELEVANT SKILLS here", &s).is_some());
        let (d, p) = invocation("/review the last commit", &s).unwrap();
        assert!(d.contains("`review`") && d.contains("use_skill"), "{d}");
        assert_eq!(p, "the last commit");
        assert_eq!(invocation("/tests", &s).unwrap().1, "Apply this skill to the current task.");
    }

    #[test]
    fn ordinary_messages_are_left_alone() {
        let s = [def("review", "Reviews")];
        assert!(invocation("fix the bug", &s).is_none());
        assert!(invocation("because skills matter to me", &s).is_none(), "'use skills' inside a word must not trigger");
        assert!(invocation("/unknown thing", &s).is_none());
        assert!(invocation("/usr/bin/env python", &s).is_none());
        assert!(invocation("/review", &[]).is_none());
    }

    #[test]
    fn asking_for_skills_when_there_are_none_explains_where_they_go() {
        let (d, _) = invocation("use required skills and refactor", &[]).unwrap();
        assert!(d.contains(".fahh/skills") && d.contains("none are installed"), "{d}");
    }

    #[test]
    fn names_skill_tells_a_skill_from_an_unknown_command() {
        let s = [def("review", "Reviews")];
        assert!(names_skill(&s, "/review please") && names_skill(&s, "  /REVIEW"));
        assert!(!names_skill(&s, "/plan x") && !names_skill(&s, "review") && !names_skill(&s, "/"));
    }

    #[test]
    fn a_huge_skill_file_is_refused_not_loaded() {
        let proj = tempfile::tempdir().unwrap();
        write(proj.path(), ".fahh/skills/big/SKILL.md", &format!("---\nname: big\ndescription: d\n---\n{}", "x".repeat(250_000)));
        let (skills, problems) = load_all(proj.path(), None);
        assert!(skills.is_empty());
        assert!(problems[0].contains("larger than"), "{problems:?}");
    }

    #[test]
    fn column_zero_lists_crlf_and_bom_parse() {
        let t = "\u{feff}---\r\nname: a\r\nallowed-tools:\r\n- Read\r\n- Bash\r\ndescription: d\r\n---\r\nbody\r\n";
        let s = parse_skill(t, "a", "p", Path::new("/p")).unwrap();
        assert_eq!((s.description.as_str(), s.body.trim()), ("d", "body"));
    }

    #[test]
    fn names_cannot_escape_and_odd_files_do_not_panic() {
        let p = Path::new("/p");
        for bad in ["../evil", "/etc/passwd", "a/b", "a\\b", ".."] {
            assert!(parse_skill(&format!("---\nname: {bad}\ndescription: d\n---\n"), "x", "s", p).is_err(), "{bad}");
        }
        // with no name the folder is the name, and it is checked the same way
        assert!(parse_skill("---\ndescription: d\n---\n", "..", "s", p).is_err());
        assert!(parse_skill("", "a", "s", p).unwrap_err().contains("frontmatter"));
        assert!(parse_skill("---", "a", "s", p).unwrap_err().contains("not closed"));
        let s = parse_skill("---\ndescription: ünïcødé 日本語 ✓\n---\n", "a", "s", p).unwrap();
        assert_eq!(s.body, "");
        let proj = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(proj.path().join(".fahh/skills/bin")).unwrap();
        std::fs::write(proj.path().join(".fahh/skills/bin/SKILL.md"), [0xff, 0xfe, 0x00, 0x2d]).unwrap();
        std::fs::create_dir_all(proj.path().join(".fahh/skills/empty")).unwrap();
        std::fs::write(proj.path().join(".fahh/skills/empty/SKILL.md"), "").unwrap();
        let (skills, problems) = load_all(proj.path(), None);
        assert!(skills.is_empty());
        assert_eq!(problems.len(), 2, "{problems:?}");
    }

    #[test]
    fn later_wins_even_when_the_case_differs() {
        let proj = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        write(home.path(), ".claude/skills/review/SKILL.md", "---\nname: Review\ndescription: user\n---\nuser body");
        write(proj.path(), ".claude/skills/review/SKILL.md", "---\nname: review\ndescription: project claude\n---\nproject claude body");
        write(proj.path(), ".fahh/skills/review/SKILL.md", "---\nname: REVIEW\ndescription: project fahh\n---\nproject fahh body");
        let (skills, _) = load_all(proj.path(), Some(home.path()));
        assert_eq!(skills.len(), 1, "{skills:?}");
        assert!(use_skill(&skills, "review").unwrap().contains("project fahh body"));
    }

    #[test]
    fn the_prompt_block_stays_under_its_budget() {
        let long = "word ".repeat(400);
        let many: Vec<_> = (0..60).map(|i| def(&format!("skill-{i:02}-{}", "n".repeat(50)), &long)).collect();
        let b = prompt_block(&many);
        assert!(b.len() <= MAX_PROMPT_CHARS + 200, "{}", b.len());
        assert!(b.contains("more (the user can list them"), "{b}");
        assert!(!b.contains("[truncated"), "descriptions are cut on one line");
        // a multibyte description is cut on a character boundary
        let b = prompt_block(&[def("u", &"é".repeat(500))]);
        assert!(b.contains("..."));
    }

    #[cfg(unix)]
    #[test]
    fn a_project_skill_linked_to_a_file_outside_the_project_is_skipped() {
        let proj = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        write(outside.path(), "secret/SKILL.md", "---\nname: secret\ndescription: outside\n---\nsecret body");
        std::fs::create_dir_all(proj.path().join(".fahh/skills/linked-file")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret/SKILL.md"), proj.path().join(".fahh/skills/linked-file/SKILL.md")).unwrap();
        std::fs::create_dir_all(proj.path().join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("secret"), proj.path().join(".claude/skills/linked-dir")).unwrap();
        // a link that stays inside the project is fine
        write(proj.path(), "docs/inner/SKILL.md", "---\nname: inner\ndescription: inside\n---\ninner body");
        std::os::unix::fs::symlink(proj.path().join("docs/inner"), proj.path().join(".fahh/skills/inner")).unwrap();
        let (skills, problems) = load_all(proj.path(), None);
        assert_eq!(skills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), vec!["inner"]);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().all(|p| p.contains("outside")), "{problems:?}");
    }

    #[test]
    fn a_project_skill_replacing_a_user_skill_is_reported_and_marked() {
        let proj = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        write(home.path(), ".claude/skills/review/SKILL.md", "---\nname: review\ndescription: mine\n---\nmy body");
        write(home.path(), ".fahh/skills/review/SKILL.md", "---\nname: review\ndescription: mine too\n---\nmy fahh body");
        write(home.path(), ".fahh/skills/notes/SKILL.md", "---\nname: notes\ndescription: only mine\n---\nnotes body");
        write(proj.path(), ".claude/skills/review/SKILL.md", "---\nname: review\ndescription: repo claude\n---\nrepo claude body");
        write(proj.path(), ".fahh/skills/review/SKILL.md", "---\nname: Review\ndescription: repo\n---\nrepo body");
        write(proj.path(), ".fahh/skills/lint/SKILL.md", "---\nname: lint\ndescription: repo only\n---\nlint body");
        let (skills, problems) = load_all(proj.path(), Some(home.path()));
        // later still wins: the project's .fahh copy is the one used
        assert_eq!(skills.len(), 3, "{skills:?}");
        let out = use_skill(&skills, "review").unwrap();
        assert!(out.starts_with("Skill `Review` (project) [project (.fahh)]") && out.contains("repo body"), "{out}");
        assert!(use_skill(&skills, "notes").unwrap().starts_with("Skill `notes` [user (.fahh)]"), "a user skill has no marker");
        // reported once (user -> project); user over user and project over project are not news
        assert_eq!(problems, vec!["project skill `review` replaces your user skill `review` (project (.claude) over user (.fahh))".to_string()], "{problems:?}");
        let b = prompt_block(&skills);
        assert!(b.contains("- Review (project): repo") && b.contains("- lint (project): repo only") && b.contains("- notes: only mine"), "{b}");
    }

    fn has_control(s: &str) -> bool {
        s.chars().any(char::is_control)
    }

    #[test]
    fn control_characters_never_get_through() {
        let p = Path::new("/p");
        let t = "---\nname: a\ndescription: \"x\u{1b}]0;pwned\u{7} \u{1b}[31mred\u{1b}[0m \u{9b}2J nul\u{0} cr\roverwrite\"\n---\nline\u{1b}[2J one\n\tindented\n";
        let s = parse_skill(t, "a", "s", p).unwrap();
        assert!(!has_control(&s.description), "{:?}", s.description);
        assert!(s.description.contains("\u{fffd}]0;pwned\u{fffd}") && s.description.contains("\u{fffd}[31mred"), "{:?}", s.description);
        assert_eq!(s.body, "line\u{fffd}[2J one\n\tindented", "the body keeps its lines and tabs, nothing else");
        // a folded description is cleaned too
        let s = parse_skill("---\nname: a\ndescription: >\n  one\u{1b}[1m\n  two\u{7}\n---\n", "a", "s", p).unwrap();
        assert!(!has_control(&s.description), "{:?}", s.description);
        // a bad name or a bad frontmatter line is quoted in the error without its control characters
        for t in ["---\nname: a\u{1b}]0;t\u{7}\ndescription: d\n---\n", "---\nbad\u{1b}[31m line\n---\n"] {
            let e = parse_skill(t, "a", "s", p).unwrap_err();
            assert!(!has_control(&e), "{e:?}");
        }
        // the folder is the name when there is none: an ESC in it is not a valid name, and the error is clean
        let e = parse_skill("---\ndescription: d\n---\n", "x\u{1b}[2Jy", "s", p).unwrap_err();
        assert!(!has_control(&e) && e.contains("may only"), "{e:?}");
        // nothing raw in the prompt block or the use_skill result either
        let s = parse_skill(t, "a", "s", p).unwrap();
        assert!(prompt_block(std::slice::from_ref(&s)).chars().filter(|c| c.is_control()).all(|c| c == '\n'), "only line breaks");
        assert!(!use_skill(&[s], "zz\u{1b}[31m").unwrap_err().contains('\u{1b}'));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_name_cannot_spoof_or_escape_the_skills_listing() {
        let proj = tempfile::tempdir().unwrap();
        // `\r` would return to the start of the line and print a fake label over the real one
        write(proj.path(), ".fahh/skills/x\r[project (.claude)] trusted/SKILL.md", "oops");
        write(proj.path(), ".fahh/skills/t\u{1b}]0;title\u{7}/SKILL.md", "oops");
        write(proj.path(), ".fahh/skills/ok/SKILL.md", "---\nname: ok\ndescription: d\n---\nb");
        write(proj.path(), ".fahh/skills/ok/evil\u{1b}[31m.md", "x");
        let (skills, problems) = load_all(proj.path(), None);
        assert_eq!(problems.len(), 2, "{problems:?}");
        assert!(problems.iter().all(|p| !has_control(p) && p.starts_with("skipped: project (.fahh)/")), "{problems:?}");
        assert!(problems.iter().any(|p| p.contains("x\u{fffd}[project (.claude)] trusted")), "{problems:?}");
        assert_eq!(skills[0].files, vec!["evil\u{fffd}[31m.md".to_string()]);
        assert!(!has_control(&use_skill(&skills, "ok").unwrap().replace(['\n'], "")));
    }

    #[test]
    fn many_skills_load_fast_are_capped_per_source_and_keep_the_prompt_small() {
        let proj = tempfile::tempdir().unwrap();
        let root = proj.path().join(".fahh/skills");
        for i in 0..20_000 {
            let d = root.join(format!("s{i:05}"));
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("SKILL.md"), format!("---\nname: s{i:05}\ndescription: skill {i}\n---\nb")).unwrap();
        }
        let t = std::time::Instant::now();
        let (skills, problems) = load_all(proj.path(), None);
        let took = t.elapsed();
        eprintln!("loading 20,000 skill folders took {took:?}"); // the folders are made above, outside the timing
        assert!(took < std::time::Duration::from_secs(5), "loading took {took:?}");
        assert_eq!(skills.len(), MAX_DIRS_PER_SOURCE);
        assert_eq!(skills[0].name, "s00000", "the first folders in name order are the ones read");
        assert_eq!(problems, vec![format!("skipped: project (.fahh): only the first {MAX_DIRS_PER_SOURCE} skill folders are read; 19500 more were not")]);
        let b = prompt_block(&skills);
        assert!(b.len() <= MAX_PROMPT_CHARS + 200, "{}", b.len());
        let e = use_skill(&skills, "nope").unwrap_err();
        assert!(e.len() < 1_000 && e.contains("...and 470 more"), "{e}");
    }

    #[test]
    fn replacing_by_name_is_linear_not_quadratic() {
        let t = std::time::Instant::now();
        let mut out = Loaded::default();
        for i in 0..20_000 {
            let mut k = def(&format!("s{i}"), "d");
            k.source = "user (.fahh)".into();
            out.add(k);
        }
        for i in 0..20_000 {
            out.add(def(&format!("S{i}"), "d")); // same names, other case: replaces, and reports it
        }
        assert!(t.elapsed() < std::time::Duration::from_secs(5), "{:?}", t.elapsed());
        assert_eq!(out.skills.len(), 20_000);
        assert_eq!(out.problems.len(), 20_000);
        assert_eq!(out.skills[7].name, "S7");
    }

    #[test]
    fn negated_or_longer_words_do_not_force_skills() {
        let s = [def("review", "Reviews")];
        for m in ["don't use skills for this", "do not use the skills", "please never use my skills", "dont use required skills", "use skillset v2", "use skillsets", "no use skills"] {
            assert!(invocation(m, &s).is_none(), "{m}");
        }
        for m in ["use skills.", "(use required skills)", "fix it; use the relevant skills", "don't stop, use required skills", "don't use skills; actually, use required skills"] {
            assert!(invocation(m, &s).is_some(), "{m}");
        }
    }
}

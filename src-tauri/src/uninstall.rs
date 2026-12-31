//! Settings › Bram in this repo › Uninstall (worklist item `bram-uninstall`):
//! undo what Setup wrote in this repo, for every provider, and say what it did.
//!
//! - **One list with Setup.** The seeded entries of `BRAM_OWNED_ENTRIES` in
//!   `lib.rs` (the `.claude/`, `.opencode/`, `.agents/` files Setup writes)
//!   are what's removed or edited here, so the two can't drift. Each is
//!   handled the way Setup owns it: a whole-file bundle goes; a file the user
//!   can also own (`.claude/settings.json`, `.opencode/opencode.json`,
//!   `.agents/hooks.json`) loses only Bram's entries, and goes only if
//!   nothing else is left; a skill, plugin or rule goes only when it carries
//!   Bram's marker; a self-ignore `.gitignore` goes only when it's Bram's.
//! - **Instruction files** (`CLAUDE.md`, `AGENTS.md`) lose only the text
//!   between Bram's markers. A start marker without its end is left alone and
//!   reported, never cut to the end of the file (the #396 truncation).
//! - **Shared, outside the repo, stays:** the `bram-guard` link and Codex's
//!   home config serve every repo, and the guard is inert in a folder with no
//!   marker (#466).
//! - **What brings Setup back is removed:** the repo's entry in
//!   `~/.bram/folders.json` (the workflow-or-freestyle choice) and, in the
//!   state folder, the runtime dot files, whose authorization record alone
//!   reads as workflow (`resolve_folder_mode`). Jon, 2026-12-08, declarelang:
//!   after a hand cleanup the next launch "skipped the welcome, and ran
//!   workflow Setup".
//! - **The state folder goes at quit,** because a running Bram rewrites it.
//!   History goes with it: Safekeeping is how to keep a copy (Jon,
//!   2026-12-08: "just wipe history, the safekeeping / restore can bring it
//!   back"). That also removes the runtime dot files whose authorization
//!   record alone reads as workflow (`resolve_folder_mode`). A deletion
//!   that can't finish (one retry) leaves `.uninstall-incomplete` in the
//!   leftover, and the next launch's banner offers to finish it
//!   (uninstall-quit-and-hold-fixes).
//! - **Nothing is committed.** Edits to tracked files are left as a diff.
//! - **Refused** while an item is started or applied, while a turn holds a
//!   claim, and in Bram's own source repo.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Hooks whose command names one of these are Bram's (the guard link, and the
/// retired Python hooks older Setups wrote).
const BRAM_HOOK_NEEDLES: &[&str] = &[
    "bram-guard",
    "worklist-guard.py",
    "permission-menu-hook.py",
    "proposal-guard.py",
];
/// Files older Setups wrote that current Setup no longer does.
const LEGACY_FILES: &[&str] = &[
    ".claude/hooks/claude-worklist-guard.py",
    ".claude/hooks/claude-permission-menu-hook.py",
    ".claude/hooks/proposal-guard.py",
];
/// Folders Setup may have made; removed after the rest only when empty.
const MAYBE_EMPTY_DIRS: &[&str] = &[
    ".claude/skills",
    ".claude/hooks",
    ".claude",
    ".opencode/plugins",
    ".opencode",
    ".agents/rules",
    ".agents",
];
const USER_FILES_SHOWN: usize = 20;

static UNINSTALLED: AtomicBool = AtomicBool::new(false);
static STATE_RETIRED: AtomicBool = AtomicBool::new(false);
static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// The uninstall's report, which the plan route answers with afterwards.
static LAST_REPORT: Mutex<Option<Plan>> = Mutex::new(None);

struct Pending {
    root: PathBuf,
    state_dir: PathBuf,
    /// Bram's records of this repo kept outside it, under its app folders.
    outside: Vec<PathBuf>,
    /// Where Safekeeping last copied this repo, for the leftover note.
    safekeeping_to: Option<String>,
    /// The repo root, when its `.git` is one Setup created and that still
    /// has no commits (`removable_created_repo`). Checked again at quit.
    created_repo_root: Option<PathBuf>,
}

/// Setup's mark, inside `.git`, that it ran `git init` in a folder that had
/// no repo (uninstall-removes-setup-repo, judell/bram#530 item 1). Inside
/// `.git` because Uninstall deletes `.bram/` first, and because the mark
/// should go wherever the repo goes.
pub(crate) const CREATED_REPO_MARKER: &str = "bram/created-repo";

/// Called by Setup right after its own `git init` at `root`.
pub(crate) fn mark_created_repo(root: &Path) -> std::io::Result<()> {
    let marker = root.join(".git").join(CREATED_REPO_MARKER);
    if let Some(dir) = marker.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(marker, format!("{}\n", crate::unix_now_ms()))
}

/// `root/.git`, when Setup created it and nothing was ever committed to it
/// (no ref of any kind reaches a commit). Uninstall takes such a repo too:
/// it holds nothing the user made. A repo with a commit, or one Bram didn't
/// create, is never touched.
pub(crate) fn removable_created_repo(root: &Path) -> Option<PathBuf> {
    let git_dir = root.join(".git");
    if !git_dir.join(CREATED_REPO_MARKER).is_file() {
        return None;
    }
    let refs = crate::git_output_in_dir(root, &["rev-list", "--all", "--max-count=1"])?;
    let no_commits = refs.iter().all(|b| b.is_ascii_whitespace());
    no_commits.then_some(git_dir)
}

/// `.bram/.uninstall-incomplete` (uninstall-quit-and-hold-fixes): written
/// when the quit-time deletion of the state folder didn't finish, so the next
/// launch can say so instead of reading the leftover as a folder from an
/// older Bram (judell/bram#522's banner). Lives in the leftover itself: the
/// per-repo records under `~/.bram` are deleted by the same uninstall, and the
/// host already reads this folder at launch.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IncompleteNote {
    pub at_ms: i64,
    /// The deletion's error, as the OS gave it.
    pub error: String,
    /// The folder's top-level entries after the failed deletion.
    pub remaining: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safekeeping_to: Option<String>,
}

/// The note in `state_dir`, when a failed deletion left one.
pub(crate) fn read_incomplete_note(state_dir: &Path) -> Option<IncompleteNote> {
    let text =
        std::fs::read_to_string(state_dir.join(crate::guard_policy::UNINSTALL_INCOMPLETE)).ok()?;
    serde_json::from_str(&text).ok()
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum StepKind {
    Remove,
    Edit,
    Keep,
}

/// One line of the dialog: a path, what happens to it, and why in words.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub path: String,
    pub kind: StepKind,
    pub what: String,
}

/// GET /__uninstall/plan, and POST /__uninstall's report.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Plan {
    pub steps: Vec<Step>,
    /// Why it can't run now, in words, each with its way out.
    pub refusals: Vec<String>,
    /// Untracked files that are the user's own: they stay.
    pub user_files: Vec<String>,
    pub user_files_more: usize,
    pub state_dir: String,
    pub history_bytes: u64,
    /// After an uninstall: what failed.
    pub errors: Vec<String>,
    pub done: bool,
}

/// After an uninstall in this window, its report; the dialog shows it.
pub(crate) fn last_report() -> Option<Plan> {
    LAST_REPORT.lock().ok()?.clone()
}

pub(crate) fn is_uninstalled() -> bool {
    UNINSTALLED.load(Ordering::SeqCst)
}

/// True once the state folder is being retired at quit: trace writes stop,
/// so they can't recreate it.
pub(crate) fn state_retired() -> bool {
    STATE_RETIRED.load(Ordering::SeqCst)
}

struct Ctx<'a> {
    root: &'a Path,
    apply: bool,
    steps: Vec<Step>,
    errors: Vec<String>,
}

impl Ctx<'_> {
    fn step(&mut self, rel: &str, kind: StepKind, what: &str) {
        self.steps.push(Step {
            path: rel.to_string(),
            kind,
            what: what.to_string(),
        });
    }

    fn remove(&mut self, rel: &str, what: &str) {
        let p = self.root.join(rel);
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            return;
        };
        self.step(rel, StepKind::Remove, what);
        if self.apply {
            let r = if meta.is_dir() {
                std::fs::remove_dir_all(&p)
            } else {
                std::fs::remove_file(&p)
            };
            if let Err(e) = r {
                self.errors.push(format!("{rel}: {e}"));
            }
        }
    }

    fn write(&mut self, rel: &str, text: &str, what: &str) {
        self.step(rel, StepKind::Edit, what);
        if self.apply {
            if let Err(e) = std::fs::write(self.root.join(rel), text) {
                self.errors.push(format!("{rel}: {e}"));
            }
        }
    }
}

fn read(root: &Path, rel: &str) -> Option<String> {
    std::fs::read_to_string(root.join(rel)).ok()
}

/// A file that may hold Bram's text. One that's there and can't be read (no
/// permission, not UTF-8) is reported as kept, so nobody takes silence for
/// "nothing of Bram's here".
fn read_or_keep(ctx: &mut Ctx, rel: &str) -> Option<String> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match std::fs::read_to_string(ctx.root.join(rel)) {
        Ok(text) => Some(text),
        Err(e) if matches!(e.kind(), NotFound | NotADirectory) => None,
        Err(e) => {
            ctx.step(
                rel,
                StepKind::Keep,
                &format!("can't be read ({e}), so it's left as it is: take out anything of Bram's by hand"),
            );
            None
        }
    }
}

fn is_bram_hook(cmd: &str) -> bool {
    BRAM_HOOK_NEEDLES.iter().any(|n| cmd.contains(n))
}

/// Bram's loopback permissions: Setup's list, and the older spellings that
/// all name a `127.0.0.1…__route`.
fn is_bram_allow(s: &str) -> bool {
    crate::CLAUDE_CURL_ALLOW_PATTERNS.contains(&s)
        || (s.starts_with("Bash(curl") && s.contains("127.0.0.1") && s.contains("__"))
}

fn object_is_empty(v: &Value) -> bool {
    v.as_object().is_some_and(|o| o.is_empty())
}

/// Takes Bram's permissions and hooks out of a Claude settings document,
/// then whatever that leaves empty. True when anything changed.
pub(crate) fn strip_claude_settings(v: &mut Value) -> bool {
    let Some(root) = v.as_object_mut() else {
        return false;
    };
    let mut changed = false;
    if let Some(perms) = root.get_mut("permissions").and_then(|p| p.as_object_mut()) {
        if let Some(allow) = perms.get_mut("allow").and_then(|a| a.as_array_mut()) {
            let before = allow.len();
            allow.retain(|e| !e.as_str().is_some_and(is_bram_allow));
            changed |= allow.len() != before;
            if allow.is_empty() {
                perms.remove("allow");
            }
        }
    }
    if root.get("permissions").is_some_and(object_is_empty) {
        root.remove("permissions");
    }
    if let Some(hooks) = root.get_mut("hooks").and_then(|h| h.as_object_mut()) {
        for (_, event) in hooks.iter_mut() {
            let Some(entries) = event.as_array_mut() else {
                continue;
            };
            entries.retain_mut(|entry| {
                let Some(hs) = entry.get_mut("hooks").and_then(|h| h.as_array_mut()) else {
                    return true;
                };
                let before = hs.len();
                hs.retain(|h| {
                    !h.get("command")
                        .and_then(|c| c.as_str())
                        .is_some_and(is_bram_hook)
                });
                changed |= hs.len() != before;
                !hs.is_empty()
            });
        }
        hooks.retain(|_, event| !event.as_array().is_some_and(|a| a.is_empty()));
    }
    if root.get("hooks").is_some_and(object_is_empty) {
        root.remove("hooks");
    }
    changed
}

/// Removes every well-formed `start … end` block (`managed_block_range`: a
/// mention of a marker in the user's text isn't one). A start with no end
/// after it is an error, never "to the end of the file". Ok(None): nothing to
/// cut.
pub(crate) fn strip_blocks(text: &str, pairs: &[(&str, &str)]) -> Result<Option<String>, String> {
    let mut out = text.to_string();
    let mut changed = false;
    for (start, end) in pairs {
        while let Some(block) = crate::managed_block_range(&out, start, end)
            .map_err(|_| format!("its {start} has no {end} after it"))?
        {
            let (s, mut cut) = (block.start, block.end);
            // A Windows checkout may have turned the file's `\n` into `\r\n`.
            let crlf =
                out[cut..].starts_with("\r\n") || (cut == out.len() && out[..s].ends_with("\r\n"));
            let (nl, blank) = if crlf {
                ("\r\n", "\r\n\r\n")
            } else {
                ("\n", "\n\n")
            };
            if out[cut..].starts_with(nl) {
                cut += nl.len();
            }
            out.replace_range(s..cut, "");
            // Setup set the block off with a blank line: don't leave two.
            while out[s..].starts_with(nl) && (s == 0 || out[..s].ends_with(blank)) {
                out.replace_range(s..s + nl.len(), "");
            }
            // ...nor a blank line at the end, when the block closed the file.
            if s == out.len() && out.ends_with(blank) {
                let kept = out.trim_end_matches(nl).len();
                out.truncate(kept);
                out.push_str(nl);
            }
            changed = true;
        }
    }
    Ok(changed.then_some(out))
}

#[derive(Debug, PartialEq)]
enum SelfIgnore {
    /// Every line is one Setup writes.
    Brams,
    /// Setup's lines and others: git can't bring this file back, since it
    /// ignores itself, so it stays.
    Mixed,
    NotBrams,
}

/// Whose `folder`'s `.gitignore` is, against the lines Setup writes there
/// (`self_ignore_bytes`). `skills` are the skill folders carrying Bram's
/// marker. The file's own line proves nothing: a user's may have it too.
fn self_ignore_owner(text: &str, folder: &str, skills: &[String]) -> SelfIgnore {
    let setups = crate::self_ignore_bytes(folder, skills);
    let setups = String::from_utf8_lossy(&setups);
    let is_setups = |l: &str| setups.lines().any(|s| s == l);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.first() != Some(&"/.gitignore") || !lines[1..].iter().any(|l| is_setups(l)) {
        SelfIgnore::NotBrams
    } else if lines.iter().all(|l| is_setups(l)) {
        SelfIgnore::Brams
    } else {
        SelfIgnore::Mixed
    }
}

fn git_tracked(root: &Path, rel: &str) -> bool {
    crate::git_output_in_dir(root, &["ls-files", "--error-unmatch", "--", rel]).is_some()
}

/// The skill earlier Setups installed under `.claude/skills/`, which Setup now
/// takes back.
const RETIRED_SKILL: &str = "loose-ends";

/// What Setup did with an installed copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Retired {
    Removed,
    /// A link somewhere on the way to the file: it may lead anywhere.
    Symlink,
    /// The folder isn't just `SKILL.md`.
    OtherContents,
    Unmarked,
    Tracked,
    GitUnanswered,
    Failed,
}

impl Retired {
    fn as_str(self) -> &'static str {
        match self {
            Retired::Removed => "removed",
            Retired::Symlink => "symlink",
            Retired::OtherContents => "other-contents",
            Retired::Unmarked => "unmarked",
            Retired::Tracked => "tracked",
            Retired::GitUnanswered => "git-unanswered",
            Retired::Failed => "error",
        }
    }
}

/// Whether git tracks anything at `spec`, asked from `dir` so the innermost
/// repository answers. `None`: there is a repository and git didn't answer.
fn tracks(dir: &Path, spec: &str) -> Option<bool> {
    if !dir.ancestors().any(|d| d.join(".git").exists()) {
        return Some(false);
    }
    crate::git_output_in_dir(dir, &["ls-files", "--", spec]).map(|out| !out.is_empty())
}

/// Deletes the installed copy only when it is certainly Bram's and nobody
/// else's. `None` when there is none.
fn remove_retired_copy(root: &Path) -> Option<Retired> {
    let rel = format!(".claude/skills/{RETIRED_SKILL}");
    let folder = root.join(&rel);
    let file = folder.join("SKILL.md");
    if let Err(e) = std::fs::symlink_metadata(&folder) {
        return (e.kind() != std::io::ErrorKind::NotFound).then_some(Retired::Failed);
    }
    let linked = |p: &Path| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    let parents = [root.join(".claude"), root.join(".claude/skills")];
    if parents.iter().any(|p| linked(p)) || linked(&folder) || linked(&file) {
        return Some(Retired::Symlink);
    }
    let Ok(entries) = std::fs::read_dir(&folder) else {
        return Some(Retired::Failed);
    };
    let names: Vec<_> = entries.map(|e| e.map(|e| e.file_name())).collect();
    if !matches!(names.as_slice(), [Ok(n)] if n == "SKILL.md") || !file.is_file() {
        return Some(Retired::OtherContents);
    }
    let marked = std::fs::read_to_string(&file)
        .is_ok_and(|t| t.lines().any(|l| l.starts_with(crate::BRAM_SKILL_MARKER)));
    if !marked {
        return Some(Retired::Unmarked);
    }
    match (tracks(root, &rel), tracks(&folder, ".")) {
        (Some(true), _) | (_, Some(true)) => return Some(Retired::Tracked),
        (Some(false), Some(false)) => {}
        _ => return Some(Retired::GitUnanswered),
    }
    // `remove_dir`, never a recursive delete: it refuses a folder that gained
    // a file since the check.
    match std::fs::remove_file(&file).and_then(|()| std::fs::remove_dir(&folder)) {
        Ok(()) => Some(Retired::Removed),
        Err(_) => Some(Retired::Failed),
    }
}

/// Takes the retired skill's line out of the `.claude/.gitignore` Setup wrote,
/// leaving every other byte. True when the file changed.
fn drop_retired_ignore_line(root: &Path) -> std::io::Result<bool> {
    let rel = ".claude/.gitignore";
    let path = root.join(rel);
    if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file())
        || tracks(root, rel) != Some(false)
    {
        return Ok(false);
    }
    let text = std::fs::read_to_string(&path)?;
    // Setup's file starts with its own line and names the conventions.
    if text.lines().next() != Some("/.gitignore")
        || !text.lines().any(|l| l == "/bram-conventions.md")
    {
        return Ok(false);
    }
    let line = format!("/skills/{RETIRED_SKILL}/");
    let kept: String = text
        .split_inclusive('\n')
        .filter(|l| l.trim_end_matches(['\r', '\n']) != line)
        .collect();
    if kept == text {
        return Ok(false);
    }
    std::fs::write(&path, kept)?;
    Ok(true)
}

/// Setup's step. The copy goes first and its ignore line second, so it never
/// shows up as an untracked file. Answers the trace line, if there is a copy.
pub(crate) fn retire_skill(
    root: &Path,
    wrote: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Option<String> {
    let outcome = remove_retired_copy(root)?;
    let mut line_dropped = false;
    if outcome == Retired::Removed {
        let ignore = root.join(".claude/.gitignore");
        match drop_retired_ignore_line(root) {
            Ok(dropped) => {
                line_dropped = dropped;
                if dropped {
                    wrote.push(ignore.display().to_string());
                }
            }
            Err(e) => skipped.push(format!("{} ({e})", ignore.display())),
        }
    } else if outcome == Retired::Failed {
        skipped.push(format!(
            "{} (could not remove the skill an earlier Bram installed)",
            root.join(".claude/skills").join(RETIRED_SKILL).display()
        ));
    }
    Some(format!(
        "op=retired-skill outcome={} ignore-line={}",
        outcome.as_str(),
        if line_dropped { "dropped" } else { "unchanged" }
    ))
}

fn json_doc(
    ctx: &mut Ctx,
    rel: &str,
    edit: impl Fn(&mut Value) -> bool,
    empty: impl Fn(&Value) -> bool,
) {
    let Some(text) = read_or_keep(ctx, rel) else {
        return;
    };
    let Ok(mut v) = serde_json::from_str::<Value>(&text) else {
        ctx.step(
            rel,
            StepKind::Keep,
            "not plain JSON, so Bram's entries can't be found: check it by hand",
        );
        return;
    };
    if !edit(&mut v) {
        return;
    }
    if empty(&v) {
        ctx.remove(rel, "only Bram's entries were in it");
    } else {
        let body = serde_json::to_string_pretty(&v).unwrap_or_default() + "\n";
        ctx.write(rel, &body, "Bram's entries taken out; yours stay");
    }
}

fn marked_file(ctx: &mut Ctx, rel: &str, marker: &str, what: &str) {
    if read_or_keep(ctx, rel).is_some_and(|t| t.contains(marker)) {
        ctx.remove(rel, what);
    }
}

/// The `<n>` of `bram-conventions-<n>.md`, a name Setup gives a rule. The
/// stem ends with the hyphen.
fn antigravity_rule_part(name: &str) -> Option<usize> {
    name.strip_prefix(crate::ANTIGRAVITY_RULE_STEM)?
        .strip_suffix(".md")?
        .parse()
        .ok()
}

// antigravity-rule-parts-named (Jon, 2026-12-09: "why the duplication"):
// Setup cuts the rule into parts for Antigravity's size cap; say so per part.
fn antigravity_rule_label(part: usize, total: usize) -> String {
    if total > 1 {
        format!(
            "Bram's conventions, part {part} of {total}, as an Antigravity rule (cut to fit its 24,000-byte limit)"
        )
    } else {
        "Bram's conventions, as an Antigravity rule".to_string()
    }
}

fn plan_repo_files(ctx: &mut Ctx) {
    let root = ctx.root;
    // Whole-file and whole-folder bundles.
    ctx.remove(crate::ENHANCE_SIDECAR_REL, "Bram's conventions for agents");
    ctx.remove(
        crate::ENHANCE_REFERENCE_DIR_REL,
        "Bram's reference files for agents",
    );
    for rel in LEGACY_FILES {
        ctx.remove(rel, "left by an older Bram");
    }
    // Skills: only those carrying Bram's marker.
    let mut skills: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root.join(".claude/skills")) {
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        for name in names {
            let rel = format!(".claude/skills/{name}");
            if read(root, &format!("{rel}/SKILL.md"))
                .is_some_and(|t| t.contains(crate::BRAM_SKILL_MARKER))
            {
                ctx.remove(&rel, "a skill Bram added");
                skills.push(name);
            }
        }
    }
    // Shared Claude settings: Bram's entries only.
    for rel in [
        crate::ENHANCE_SETTINGS_REL,
        crate::ENHANCE_SETTINGS_LOCAL_REL,
    ] {
        json_doc(ctx, rel, strip_claude_settings, object_is_empty);
    }
    // OpenCode.
    marked_file(
        ctx,
        crate::ENHANCE_OPENCODE_PLUGIN_REL,
        crate::OPENCODE_PLUGIN_MARKER,
        "Bram's OpenCode plugin",
    );
    json_doc(
        ctx,
        crate::ENHANCE_OPENCODE_CONFIG_REL,
        |v| {
            let Some(o) = v.as_object_mut() else {
                return false;
            };
            let Some(list) = o.get_mut("instructions").and_then(|l| l.as_array_mut()) else {
                return false;
            };
            let before = list.len();
            list.retain(|e| {
                !e.as_str().is_some_and(|s| {
                    crate::opencode_instruction_paths(false).contains(&s)
                        || crate::opencode_instruction_paths(true).contains(&s)
                })
            });
            let changed = list.len() != before;
            if list.is_empty() {
                o.remove("instructions");
            }
            changed
        },
        |v| {
            v.as_object()
                .is_some_and(|o| o.keys().all(|k| k == "$schema"))
        },
    );
    // Antigravity.
    json_doc(
        ctx,
        crate::ENHANCE_ANTIGRAVITY_HOOKS_REL,
        |v| {
            v.as_object_mut()
                .is_some_and(|o| o.remove(crate::ANTIGRAVITY_HOOKS_GROUP).is_some())
        },
        object_is_empty,
    );
    if let Ok(entries) = std::fs::read_dir(root.join(crate::ENHANCE_ANTIGRAVITY_RULES_DIR_REL)) {
        // Setup's own test of a rule: its header, not the word somewhere in it.
        let mut rules: Vec<(usize, String)> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                Some((antigravity_rule_part(&name)?, name))
            })
            .map(|(part, name)| {
                let rel = format!("{}/{name}", crate::ENHANCE_ANTIGRAVITY_RULES_DIR_REL);
                (part, rel)
            })
            .collect();
        rules.sort();
        rules.retain(|(_, rel)| {
            read_or_keep(ctx, rel)
                .is_some_and(|t| crate::antigravity_rule_is_bram_managed(t.as_bytes()))
        });
        let total = rules.len();
        for (part, rel) in &rules {
            ctx.remove(rel, &antigravity_rule_label(*part, total));
        }
    }
    // Each shared folder's self-ignore file, when it's Bram's.
    for folder in [".claude", ".opencode", ".agents"] {
        let rel = format!("{folder}/.gitignore");
        let Some(text) = read_or_keep(ctx, &rel) else {
            continue;
        };
        match self_ignore_owner(&text, folder, &skills) {
            SelfIgnore::Brams => ctx.remove(&rel, "Bram's ignore list for its own files here"),
            SelfIgnore::Mixed => ctx.step(
                &rel,
                StepKind::Keep,
                "has lines that may be yours, so it's left as it is: delete it by hand if you don't need it",
            ),
            SelfIgnore::NotBrams => {}
        }
    }
    // Instruction files: the text between Bram's markers.
    let pairs = [(crate::ENHANCE_MARKER_START, crate::ENHANCE_MARKER_END)];
    for rel in ["CLAUDE.md", crate::ENHANCE_CODEX_AGENTS_REL] {
        let Some(text) = read_or_keep(ctx, rel) else {
            continue;
        };
        match strip_blocks(&text, &pairs) {
            Ok(None) => {}
            Ok(Some(rest)) if rest.trim().is_empty() => {
                ctx.remove(rel, "only Bram's block was in it")
            }
            Ok(Some(rest)) => ctx.write(rel, &rest, "Bram's block taken out; your text stays"),
            Err(e) => ctx.step(
                rel,
                StepKind::Keep,
                &format!("{e}, so it's left as it is: remove Bram's block by hand"),
            ),
        }
    }
    // The app-server config: the repo's own once it's committed.
    if root.join(".bram.json").is_file() {
        if git_tracked(root, ".bram.json") {
            ctx.step(
                ".bram.json",
                StepKind::Keep,
                "committed, so it's this repo's own app settings",
            );
        } else {
            ctx.remove(".bram.json", "how Bram runs this repo's app");
        }
    }
    if ctx.apply {
        for rel in MAYBE_EMPTY_DIRS {
            let _ = std::fs::remove_dir(root.join(rel)); // fails, harmlessly, unless empty
        }
    }
}

fn refusals(root: &Path, state_dir: &Path) -> Vec<String> {
    #[derive(Deserialize)]
    struct Item {
        id: String,
        #[serde(default)]
        status: String,
        #[serde(default, rename = "begunAtMs")]
        begun_at_ms: Option<i64>,
    }
    #[derive(Deserialize)]
    struct Worklist {
        #[serde(default)]
        items: Vec<Item>,
    }
    let mut out = Vec::new();
    if root.join(crate::ENHANCE_SOURCE_BUNDLE_REL).exists() {
        out.push("This is Bram's own source repo, which Bram can't be uninstalled from.".into());
        return out;
    }
    // Only a missing file means nothing is started: one that can't be read
    // may hide a started item, and its drafts and history go at quit.
    let worklist = match std::fs::read(state_dir.join("worklist.json")) {
        Ok(b) => serde_json::from_slice::<Worklist>(&b).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Worklist { items: Vec::new() }),
        Err(e) => Err(e.to_string()),
    };
    if let Err(e) = &worklist {
        out.push(format!(
            "Bram can't read worklist.json ({e}), so it can't tell whether an item is started. \
             Ask your agent to repair the file, then try again."
        ));
    }
    for item in worklist.map(|w| w.items).unwrap_or_default() {
        if item.status == "applied" || item.begun_at_ms.is_some() {
            out.push(format!(
                "{} is started. Commit or Drop it on the Worklist first.",
                item.id
            ));
        }
    }
    match std::fs::read_to_string(state_dir.join(crate::INFLIGHT_CLAIM_REL)) {
        Ok(claim) if claim.trim().is_empty() => {}
        Ok(_) => out.push("A turn is working on an item. Wait for it to end, or stop it.".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => out.push(format!(
            "Bram can't read {} ({e}), so it can't tell whether a turn is working on an item. \
             If none is, delete that file, then try again.",
            crate::INFLIGHT_CLAIM_REL
        )),
    }
    out
}

fn dir_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => dir_bytes(&e.path()),
            Ok(_) => e.metadata().map(|m| m.len()).unwrap_or(0),
            Err(_) => 0,
        })
        .sum()
}

/// The user's untracked files: what stays, shown so nobody wonders.
fn user_files(root: &Path, steps: &[Step]) -> (Vec<String>, usize) {
    let args = ["ls-files", "-z", "--others", "--exclude-standard"];
    let Some(listed) = crate::git_output_in_dir(root, &args) else {
        return (Vec::new(), 0);
    };
    let gone = |rel: &str| {
        rel.starts_with(".bram/")
            || steps
                .iter()
                .filter(|s| s.kind == StepKind::Remove)
                .any(|s| rel == s.path || rel.starts_with(&format!("{}/", s.path)))
    };
    let all: Vec<String> = listed
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .map(|r| String::from_utf8_lossy(r).to_string())
        .filter(|r| !gone(r))
        .collect();
    let more = all.len().saturating_sub(USER_FILES_SHOWN);
    (all.into_iter().take(USER_FILES_SHOWN).collect(), more)
}

/// What an uninstall would do (apply false), or does (apply true). Applying
/// a plan with refusals does nothing.
/// `outside`: Bram's records of this repo under its app folders (the
/// worklist state, the last session, the startup greeting, the spending
/// ledger), which only the caller can locate. They go at quit with the state
/// folder, so a later launch finds nothing of this repo's past.
pub(crate) fn run(
    root: &Path,
    state_dir: &Path,
    outside: &[PathBuf],
    safekeeping_to: Option<&str>,
    apply: bool,
) -> Plan {
    let refusals = refusals(root, state_dir);
    let mut ctx = Ctx {
        root,
        apply: apply && refusals.is_empty(),
        steps: Vec::new(),
        errors: Vec::new(),
    };
    plan_repo_files(&mut ctx);
    let created_repo = removable_created_repo(root);
    if created_repo.is_some() {
        ctx.steps.push(Step {
            path: ".git".into(),
            kind: StepKind::Remove,
            what: "the git repository Setup created here, with nothing ever committed to it; \
                   deleted when Bram quits"
                .into(),
        });
    }
    if outside.iter().any(|p| p.exists()) {
        ctx.steps.push(Step {
            path: "Bram's records of this repo outside it".into(),
            kind: StepKind::Remove,
            what: "its worklist state, last session, startup greeting and spending history, \
                   kept in Bram's app folders; deleted when Bram quits"
                .into(),
        });
    }
    let (user_files, user_files_more) = user_files(root, &ctx.steps);
    let applied = ctx.apply;
    if applied {
        forget_folder_mode(root, &mut ctx.errors);
        if let Ok(mut p) = PENDING.lock() {
            *p = Some(Pending {
                root: root.to_path_buf(),
                state_dir: state_dir.to_path_buf(),
                outside: outside.to_vec(),
                safekeeping_to: safekeeping_to.map(str::to_string),
                created_repo_root: created_repo.as_ref().map(|_| root.to_path_buf()),
            });
        }
        UNINSTALLED.store(true, Ordering::SeqCst);
    }
    let plan = Plan {
        steps: ctx.steps,
        refusals,
        user_files,
        user_files_more,
        state_dir: state_dir
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default(),
        history_bytes: dir_bytes(state_dir),
        errors: ctx.errors,
        done: applied,
    };
    if applied {
        if let Ok(mut last) = LAST_REPORT.lock() {
            *last = Some(plan.clone());
        }
    }
    plan
}

/// The repo's entry in `~/.bram/folders.json`: without it the next launch
/// asks, as for a new folder, instead of running Setup again. Also used at
/// launch for a stale record (`forget_stale_folder_record`).
pub(crate) fn forget_folder_mode(root: &Path, errors: &mut Vec<String>) {
    let Some(path) = crate::folder_modes_path() else {
        return;
    };
    let mut modes = match crate::try_read_folder_modes(&path) {
        Ok(modes) => modes,
        Err(e) => {
            errors.push(e);
            return;
        }
    };
    if modes
        .folders
        .remove(&crate::folder_mode_key(root))
        .is_none()
    {
        return;
    }
    let text = serde_json::to_string_pretty(&modes).map(|t| t + "\n");
    if let Err(e) = text
        .map_err(|e| e.to_string())
        .and_then(|t| crate::atomic_write_text(&path, &t))
    {
        errors.push(format!("~/.bram/folders.json: {e}"));
    }
}

/// At quit, after everything Bram started has stopped: delete the state
/// folder. Runs once; later exit paths find nothing pending.
///
/// `remove_dir_all` stops at its first error, so a late writer (the one
/// failure seen: the config reload respawning the project server into
/// `bram-traces/`, cognitive-tours 2026-12-09) leaves a half-deleted folder.
/// One retry after a pause, then the leftover gets its note.
pub(crate) fn finish_at_exit() -> Option<String> {
    let pending = PENDING.lock().ok()?.take()?;
    STATE_RETIRED.store(true, Ordering::SeqCst);
    let dir = &pending.state_dir;
    let claims = claim_refs(dir);
    let mut report =
        match delete_state_dir(dir, crate::unix_now_ms(), pending.safekeeping_to.as_deref()) {
            Ok(retried) => format!("state folder {}: deleted retried={retried}", dir.display()),
            Err((e, note)) => format!("state folder {}: {e} note={note}", dir.display()),
        };
    report.push_str(&format!(
        " claim_refs_deleted={}",
        remove_claim_refs(&pending.root, &claims)
    ));
    let (gone, failed) = remove_outside(&pending.outside);
    report.push_str(&format!(" outside_deleted={gone}"));
    for f in failed {
        report.push_str(&format!(" outside_failed={f}"));
    }
    // uninstall-removes-setup-repo: checked again here, since a commit could
    // land between the click and the quit.
    if let Some(root) = &pending.created_repo_root {
        match removable_created_repo(root) {
            Some(git_dir) => match std::fs::remove_dir_all(&git_dir) {
                Ok(()) => report.push_str(" created_repo=deleted"),
                Err(e) => report.push_str(&format!(" created_repo_failed={e}")),
            },
            None => report.push_str(" created_repo=kept(has-commits)"),
        }
    }
    Some(report)
}

/// The `refs/bram/claims/*` this project's record names. Only those: linked
/// worktrees share the repo's refs, and `refs/bram/safety/*` are the user's.
fn claim_refs(state_dir: &Path) -> Vec<String> {
    let doc: Value = std::fs::read_to_string(state_dir.join(crate::CLAIM_INTERVALS_REL))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let intervals = doc["intervals"].as_array().into_iter().flatten();
    intervals
        .filter_map(|i| i["ref"].as_str())
        .filter(|r| r.starts_with("refs/bram/claims/"))
        .map(str::to_string)
        .collect()
}

/// Delete `refs` from the repo; how many went.
fn remove_claim_refs(root: &Path, refs: &[String]) -> usize {
    refs.iter()
        .filter(|r| crate::git_output_in_dir(root, &["update-ref", "-d", r]).is_some())
        .count()
}

/// Delete the state folder, once more after `RETRY_PAUSE` if the first walk
/// fails. `Ok(retried)` says whether the retry was needed. On a second
/// failure the folder keeps an `IncompleteNote`; `Err((error, note))` says
/// whether the note was written (`written`) or why not.
pub(crate) fn delete_state_dir(
    dir: &Path,
    now_ms: i64,
    safekeeping_to: Option<&str>,
) -> Result<bool, (String, String)> {
    const RETRY_PAUSE: std::time::Duration = std::time::Duration::from_millis(250);
    let first = match std::fs::remove_dir_all(dir) {
        Ok(()) => return Ok(false),
        Err(e) => e,
    };
    if !dir.exists() {
        return Ok(false);
    }
    std::thread::sleep(RETRY_PAUSE);
    let second = match std::fs::remove_dir_all(dir) {
        Ok(()) => return Ok(true),
        Err(e) => e,
    };
    if !dir.exists() {
        return Ok(true);
    }
    let error = format!("{first}; retry: {second}");
    let mut remaining: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    remaining.sort();
    let note = IncompleteNote {
        at_ms: now_ms,
        error: error.clone(),
        remaining,
        safekeeping_to: safekeeping_to.map(str::to_string),
    };
    let written = serde_json::to_string_pretty(&note)
        .map_err(|e| e.to_string())
        .and_then(|t| {
            std::fs::write(
                dir.join(crate::guard_policy::UNINSTALL_INCOMPLETE),
                t + "\n",
            )
            .map_err(|e| e.to_string())
        });
    Err((
        error,
        match written {
            Ok(()) => "written".to_string(),
            Err(e) => format!("not-written({e})"),
        },
    ))
}

/// Delete each record, with a database's `-wal` and `-shm` beside it. A
/// record that isn't there is fine. Returns how many went, and what failed.
pub(crate) fn remove_outside(paths: &[PathBuf]) -> (usize, Vec<String>) {
    let mut gone = 0;
    let mut failed = Vec::new();
    for p in paths {
        let mut all = vec![p.clone()];
        if p.extension().is_some_and(|e| e == "db") {
            for side in ["-wal", "-shm"] {
                let mut s = p.clone().into_os_string();
                s.push(side);
                all.push(PathBuf::from(s));
            }
        }
        for f in all {
            match std::fs::remove_file(&f) {
                Ok(()) => gone += 1,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => failed.push(format!("{}: {e}", f.display())),
            }
        }
    }
    (gone, failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_settings_lose_only_brams_entries() {
        let mut v = json!({
            "permissions": {"allow": [crate::CLAUDE_CURL_ALLOW_PATTERNS[0], "Bash(npm test)",
                "Bash(curl -sS \"http://127.0.0.1*__worklist*)"]},
            "hooks": {
                "PreToolUse": [
                    {"matcher": "Edit", "hooks": [{"type": "command", "command": "\"/Users/x/.bram/bram-guard\" guard claude-worklist"}]},
                    {"matcher": "Bash", "hooks": [{"type": "command", "command": "my-linter"}]}
                ],
                "PermissionRequest": [
                    {"hooks": [{"type": "command", "command": "\"/Users/x/.bram/bram-guard\" guard claude-permission-menu"}]}
                ]
            },
            "model": "opus"
        });
        assert!(strip_claude_settings(&mut v));
        assert_eq!(
            v,
            json!({
                "permissions": {"allow": ["Bash(npm test)"]},
                "hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "my-linter"}]}]},
                "model": "opus"
            })
        );
        let mut only_bram =
            json!({"permissions": {"allow": [crate::CLAUDE_CURL_ALLOW_PATTERNS[1]]}});
        assert!(strip_claude_settings(&mut only_bram));
        assert!(object_is_empty(&only_bram));
    }

    #[test]
    fn blocks_go_and_an_unterminated_one_is_refused() {
        let pairs = [("<!-- bram:start -->", "<!-- bram:end -->")];
        let t = "<!-- bram:start -->\n@x\n<!-- bram:end -->\n\n# Mine\nkeep\n";
        assert_eq!(strip_blocks(t, &pairs).unwrap().unwrap(), "# Mine\nkeep\n");
        let mid = "# Mine\n\n<!-- bram:start -->\n@x\n<!-- bram:end -->\n\nmore\n";
        assert_eq!(
            strip_blocks(mid, &pairs).unwrap().unwrap(),
            "# Mine\n\nmore\n"
        );
        assert_eq!(strip_blocks("# Mine\n", &pairs).unwrap(), None);
        assert!(strip_blocks("# Mine\n<!-- bram:start -->\nlost end\n", &pairs).is_err());
    }

    #[test]
    fn a_mention_of_the_marker_above_the_block_keeps_the_users_text() {
        let pairs = [("<!-- bram:start -->", "<!-- bram:end -->")];
        let mine = "Bram's text sits after `<!-- bram:start -->`.\n\n# Mine\nkeep\n";
        let t = format!("{mine}\n<!-- bram:start -->\n@x\n<!-- bram:end -->\n");
        assert_eq!(strip_blocks(&t, &pairs).unwrap().unwrap(), mine);
        assert_eq!(strip_blocks(mine, &pairs).unwrap(), None);
    }

    #[test]
    fn a_block_with_windows_line_endings_leaves_no_blank_lines() {
        let pairs = [("<!-- bram:start -->", "<!-- bram:end -->")];
        let block = "<!-- bram:start -->\n@x\n<!-- bram:end -->\n";
        for (text, left) in [
            (format!("# Mine\n\n{block}"), "# Mine\n"),
            (format!("# Mine\n\n{block}\nkeep\n"), "# Mine\n\nkeep\n"),
            (format!("{block}\n# Mine\n"), "# Mine\n"),
        ] {
            assert_eq!(strip_blocks(&text, &pairs).unwrap().unwrap(), left);
            assert_eq!(
                strip_blocks(&text.replace('\n', "\r\n"), &pairs)
                    .unwrap()
                    .unwrap(),
                left.replace('\n', "\r\n")
            );
        }
    }

    #[test]
    fn self_ignore_is_recognized_and_a_users_is_not() {
        let owner = |t: &str| self_ignore_owner(t, ".claude", &[]);
        assert_eq!(
            owner("/.gitignore\n/bram-conventions.md\n/bram-reference/\n"),
            SelfIgnore::Brams
        );
        assert_eq!(owner("node_modules\n"), SelfIgnore::NotBrams);
        assert_eq!(owner("/.gitignore\nsecrets.txt\n"), SelfIgnore::NotBrams);
    }

    #[test]
    fn antigravity_rule_parts_are_named_and_a_lone_one_is_plain() {
        assert_eq!(antigravity_rule_label(1, 2), "Bram's conventions, part 1 of 2, as an Antigravity rule (cut to fit its 24,000-byte limit)");
        assert_eq!(antigravity_rule_label(2, 2), "Bram's conventions, part 2 of 2, as an Antigravity rule (cut to fit its 24,000-byte limit)");
        assert_eq!(
            antigravity_rule_label(1, 1),
            "Bram's conventions, as an Antigravity rule"
        );
        // The name Setup writes, from the function that writes it.
        let written = crate::antigravity_rule_path(Path::new("/r"), 10);
        let name = written.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(antigravity_rule_part(&name), Some(10));
        assert_eq!(antigravity_rule_part("bram-conventions-x.md"), None);
    }

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[test]
    fn plan_then_apply_removes_setups_files_and_keeps_the_users() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let root = s.0.join("repo");
        let state = root.join(".bram");
        write(&s.0, "cache/worklist-state/repo.db", "db");
        let outside = vec![s.0.join("cache/worklist-state/repo.db")];
        write(&root, ".bram/worklist.json", "{\"items\":[]}");
        write(&root, ".claude/bram-conventions.md", "c");
        write(&root, ".claude/bram-reference/environment.md", "r");
        write(
            &root,
            ".claude/skills/loose-ends/SKILL.md",
            "<!-- bram-managed: skill -->\n",
        );
        write(&root, ".claude/skills/mine/SKILL.md", "my skill\n");
        write(
            &root,
            ".claude/.gitignore",
            "/.gitignore\n/bram-conventions.md\n",
        );
        write(
            &root,
            ".claude/settings.json",
            &json!({"permissions": {"allow": [crate::CLAUDE_CURL_ALLOW_PATTERNS[0]]}}).to_string(),
        );
        write(
            &root,
            "CLAUDE.md",
            "# Mine\n\n<!-- bram:start -->\n@.claude/bram-conventions.md\n<!-- bram:end -->\n",
        );
        write(
            &root,
            "AGENTS.md",
            "<!-- bram:start -->\nonly bram\n<!-- bram:end -->\n",
        );
        write(
            &root,
            ".opencode/opencode.json",
            &json!({"$schema": "x", "instructions": [crate::ENHANCE_SIDECAR_REL]}).to_string(),
        );
        write(
            &root,
            crate::ENHANCE_OPENCODE_PLUGIN_REL,
            &format!("// {}\n", crate::OPENCODE_PLUGIN_MARKER),
        );
        let hooks = json!({crate::ANTIGRAVITY_HOOKS_GROUP: {"PreToolUse": []}, "mine": {}});
        write(
            &root,
            crate::ENHANCE_ANTIGRAVITY_HOOKS_REL,
            &hooks.to_string(),
        );
        let rule = crate::antigravity_rule_header(1, 1) + "c";
        write(&root, ".agents/rules/bram-conventions-1.md", &rule);
        write(&root, "notes.md", "mine");

        let plan = run(&root, &state, &outside, None, false);
        assert!(plan.refusals.is_empty(), "{:?}", plan.refusals);
        assert!(!plan.done);
        assert!(
            root.join(".claude/bram-conventions.md").exists(),
            "a plan changes nothing"
        );
        let removed: Vec<&str> = plan
            .steps
            .iter()
            .filter(|s| s.kind == StepKind::Remove)
            .map(|s| s.path.as_str())
            .collect();
        assert!(removed.contains(&".claude/skills/loose-ends"));
        assert!(!removed.contains(&".claude/skills/mine"));
        assert!(removed.contains(&"Bram's records of this repo outside it"));
        assert!(outside[0].exists(), "outside records wait for quit");

        let report = run(&root, &state, &outside, Some("/safe/repo"), true);
        assert!(
            report.done && report.errors.is_empty(),
            "{:?}",
            report.errors
        );
        assert!(!root.join(".claude/bram-conventions.md").exists());
        assert!(!root.join(".claude/bram-reference").exists());
        assert!(!root.join(".claude/settings.json").exists());
        assert!(!root.join(".claude/.gitignore").exists());
        assert!(!root.join("AGENTS.md").exists());
        assert!(!root.join(".opencode").exists());
        assert!(!root.join(".agents/rules").exists());
        let hooks = std::fs::read_to_string(root.join(crate::ENHANCE_ANTIGRAVITY_HOOKS_REL));
        let hooks: Value = serde_json::from_str(&hooks.unwrap()).unwrap();
        assert_eq!(hooks, json!({"mine": {}}));
        assert!(root.join(".claude/skills/mine/SKILL.md").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("CLAUDE.md")).unwrap(),
            "# Mine\n"
        );
        assert!(root.join("notes.md").exists());
        UNINSTALLED.store(false, Ordering::SeqCst);
        let _ = PENDING.lock().unwrap().take();
        let _ = LAST_REPORT.lock().unwrap().take();
    }

    #[test]
    fn the_claim_refs_this_project_made_go_and_other_refs_stay() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let state = s.0.join(".bram");
        write(
            &s.0,
            ".bram/.claim-intervals.json",
            r#"{"intervals":[{"ref":"refs/bram/claims/1"},{"ref":"refs/heads/mine"}]}"#,
        );
        let git = |args: &[&str]| crate::git_stdout_in_dir(&s.0, args).unwrap();
        git(&["init", "-q"]);
        let tree = git(&["write-tree"]);
        // 2 is another worktree's: refs are shared, its record isn't here.
        let kept = [
            "refs/bram/claims/2",
            "refs/bram/safety/mine",
            "refs/heads-up/mine",
        ];
        for name in ["refs/bram/claims/1"].iter().chain(&kept) {
            git(&["update-ref", name, tree.trim()]);
        }
        assert_eq!(remove_claim_refs(&s.0, &claim_refs(&state)), 1);
        let left = git(&["for-each-ref", "--format=%(refname)"]);
        assert_eq!(left.lines().collect::<Vec<_>>(), kept);
    }

    #[test]
    fn a_file_named_like_the_state_folder_is_listed_as_staying() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        write(&s.0, ".bram/worklist.json", "{}");
        write(&s.0, ".bramble/x", "mine");
        write(&s.0, ".bram.json~", "mine");
        assert!(crate::git_output_in_dir(&s.0, &["init", "-q"]).is_some());
        let (stay, more) = user_files(&s.0, &[]);
        assert_eq!(
            (stay, more),
            (vec![".bram.json~".into(), ".bramble/x".into()], 0)
        );
    }

    #[test]
    fn outside_records_go_with_their_database_sidecars() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        write(&s.0, "worklist-state/repo.db", "db");
        write(&s.0, "worklist-state/repo.db-wal", "w");
        write(&s.0, "last-active-session/repo.json", "{}");
        let paths = vec![
            s.0.join("worklist-state/repo.db"),
            s.0.join("last-active-session/repo.json"),
            s.0.join("token-ledger/repo.db"),
        ];
        let (gone, failed) = remove_outside(&paths);
        assert_eq!((gone, failed.len()), (3, 0), "{failed:?}");
        assert!(!s.0.join("worklist-state/repo.db-wal").exists());
        assert!(s.0.join("worklist-state").exists(), "only the records go");
    }

    #[test]
    fn a_repo_setup_created_goes_only_while_it_has_no_commits() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        std::fs::create_dir_all(&s.0).unwrap();
        let git = |args: &[&str]| {
            let ok = std::process::Command::new("git")
                .arg("-C")
                .arg(&s.0)
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        // Not Bram's: no mark, never removable.
        assert_eq!(removable_created_repo(&s.0), None);
        mark_created_repo(&s.0).unwrap();
        assert_eq!(removable_created_repo(&s.0), Some(s.0.join(".git")));
        git(&["commit", "-q", "--allow-empty", "-m", "mine"]);
        assert_eq!(removable_created_repo(&s.0), None);
    }

    #[test]
    fn a_deletion_that_finishes_leaves_no_note() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let dir = s.0.join(".bram");
        write(&dir, "worklist.json", "{}");
        write(&dir, "worklist-drafts/a.md", "# a");
        assert_eq!(delete_state_dir(&dir, 1, None), Ok(false));
        assert!(!dir.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_deletion_that_cannot_finish_leaves_the_note() {
        use std::os::unix::fs::PermissionsExt;
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let dir = s.0.join(".bram");
        write(&dir, "worklist.json", "{}");
        write(&dir, "bram-traces/held/x.log", "x");
        // An unlistable subfolder: the walk can't empty it, twice.
        let held = dir.join("bram-traces/held");
        std::fs::set_permissions(&held, std::fs::Permissions::from_mode(0o000)).unwrap();
        let result = delete_state_dir(&dir, 7, Some("/safe/repo"));
        std::fs::set_permissions(&held, std::fs::Permissions::from_mode(0o755)).unwrap();
        let (error, note) = result.expect_err("the held folder stops the walk");
        assert!(error.contains("retry:"), "{error}");
        assert_eq!(note, "written");
        let read = read_incomplete_note(&dir).expect("note parses");
        assert_eq!(read.at_ms, 7);
        assert_eq!(read.safekeeping_to.as_deref(), Some("/safe/repo"));
        assert!(
            read.remaining.contains(&"bram-traces".to_string()),
            "{read:?}"
        );
        // The wire shape the pane and the next launch read.
        let v = serde_json::to_value(&read).unwrap();
        assert_eq!(v["atMs"], 7);
        assert_eq!(v["safekeepingTo"], "/safe/repo");
        assert!(v["remaining"].is_array());
        assert!(v["error"].is_string());
        assert!(v.get("safekeeping_to").is_none());
    }

    #[test]
    fn a_started_item_refuses() {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let root = s.0.join("repo");
        write(
            &root,
            ".bram/worklist.json",
            "{\"items\":[{\"id\":\"x\",\"status\":\"proposed\",\"begunAtMs\":1}]}",
        );
        write(&root, ".claude/bram-conventions.md", "c");
        let report = run(&root, &root.join(".bram"), &[], None, true);
        assert_eq!(report.refusals.len(), 1);
        assert!(!report.done);
        assert!(root.join(".claude/bram-conventions.md").exists());
    }

    fn scratch_repo() -> (Scratch, PathBuf) {
        let s =
            Scratch(std::env::temp_dir().join(format!("bram-uninstall-{}", uuid::Uuid::new_v4())));
        let root = s.0.join("repo");
        std::fs::create_dir_all(&root).unwrap();
        (s, root)
    }

    fn step_kind(plan: &Plan, rel: &str) -> Option<StepKind> {
        plan.steps.iter().find(|s| s.path == rel).map(|s| s.kind)
    }

    // What an earlier Setup left: the marked copy and its `.gitignore`.
    const SKILL: &str = ".claude/skills/loose-ends/SKILL.md";
    const MARKED: &str = "---\nname: loose-ends\n---\n\n<!-- bram-managed: skill -->\n";
    const OLD_IGNORE: &str =
        "/.gitignore\n/bram-conventions.md\n/skills/loose-ends/\n/skills/mine/\n";
    const NEW_IGNORE: &str = "/.gitignore\n/bram-conventions.md\n/skills/mine/\n";

    fn git(root: &Path, args: &[&str]) {
        assert!(
            crate::git_output_in_dir(root, args).is_some(),
            "git {args:?}"
        );
    }

    fn installed() -> (Scratch, PathBuf) {
        let (s, root) = scratch_repo();
        git(&root, &["init", "-q"]);
        write(&root, SKILL, MARKED);
        write(&root, ".claude/.gitignore", OLD_IGNORE);
        (s, root)
    }

    fn setup_step(root: &Path) -> (Option<String>, Vec<String>) {
        let (mut wrote, mut skipped) = (Vec::new(), Vec::new());
        let trace = retire_skill(root, &mut wrote, &mut skipped);
        assert!(skipped.is_empty(), "{skipped:?}");
        (trace, wrote)
    }

    fn ignore_text(root: &Path) -> String {
        std::fs::read_to_string(root.join(".claude/.gitignore")).unwrap()
    }

    fn assert_kept(root: &Path, reason: &str) {
        let (trace, wrote) = setup_step(root);
        assert_eq!(
            trace.unwrap(),
            format!("op=retired-skill outcome={reason} ignore-line=unchanged")
        );
        assert!(wrote.is_empty(), "{wrote:?}");
        assert!(root.join(SKILL).exists(), "{reason}");
        assert_eq!(ignore_text(root), OLD_IGNORE, "{reason}");
    }

    #[test]
    fn setup_takes_back_a_marked_untracked_skill_and_its_ignore_line_once() {
        let (_s, root) = installed();
        let (trace, wrote) = setup_step(&root);
        assert_eq!(
            trace.unwrap(),
            "op=retired-skill outcome=removed ignore-line=dropped"
        );
        assert_eq!(wrote.len(), 1, "{wrote:?}");
        assert!(!root.join(".claude/skills/loose-ends").exists());
        assert_eq!(ignore_text(&root), NEW_IGNORE);
        // A second Setup changes nothing.
        assert_eq!(setup_step(&root), (None, Vec::new()));
        assert_eq!(ignore_text(&root), NEW_IGNORE);
    }

    #[test]
    fn setup_leaves_a_gitignore_it_did_not_write() {
        let (_s, root) = installed();
        let mine = "/skills/loose-ends/\n";
        write(&root, ".claude/.gitignore", mine);
        setup_step(&root);
        assert!(!root.join(SKILL).exists());
        assert_eq!(ignore_text(&root), mine);
    }

    #[test]
    fn setup_keeps_a_skill_that_is_tracked_unmarked_or_not_alone() {
        let (_s, root) = installed();
        git(&root, &["add", "-f", SKILL]);
        assert_kept(&root, "tracked");

        let (_s, root) = installed();
        write(&root, SKILL, "about <!-- bram-managed skills\n");
        assert_kept(&root, "unmarked");

        let (_s, root) = installed();
        write(&root, ".claude/skills/loose-ends/notes.md", "mine");
        assert_kept(&root, "other-contents");

        // A repository git can't read.
        let (_s, root) = installed();
        std::fs::remove_dir_all(root.join(".git")).unwrap();
        write(&root, ".git", "gitdir: nowhere\n");
        assert_kept(&root, "git-unanswered");
    }

    #[cfg(unix)]
    #[test]
    fn setup_keeps_a_skill_reached_through_a_link() {
        use std::os::unix::fs::symlink;
        for linked in [SKILL, ".claude/skills/loose-ends", ".claude/skills"] {
            let (s, root) = installed();
            let elsewhere = s.0.join("elsewhere");
            std::fs::rename(root.join(linked), &elsewhere).unwrap();
            symlink(&elsewhere, root.join(linked)).unwrap();
            assert_kept(&root, "symlink");
        }
    }

    #[test]
    fn a_board_that_cannot_be_read_refuses() {
        let (_s, root) = scratch_repo();
        let state = root.join(".bram");
        write(&root, "keep.md", "x");
        let refused = |plan: Plan| plan.refusals.len();
        assert_eq!(refused(run(&root, &state, &[], None, false)), 0, "no board");
        // One item with no id hides a started one.
        write(
            &root,
            ".bram/worklist.json",
            r#"{"items":[{"status":"proposed"},{"id":"x","begunAtMs":1}]}"#,
        );
        assert_eq!(refused(run(&root, &state, &[], None, false)), 1);
        write(&root, ".bram/worklist.json", r#"{"items":[]}"#);
        assert_eq!(refused(run(&root, &state, &[], None, false)), 0);
        // A claim that exists and can't be read as text.
        std::fs::write(state.join(crate::INFLIGHT_CLAIM_REL), [0xff, 0xfe]).unwrap();
        assert_eq!(refused(run(&root, &state, &[], None, false)), 1);
    }

    #[test]
    fn a_self_ignore_with_the_users_lines_is_kept_and_reported() {
        let (_s, root) = scratch_repo();
        let state = root.join(".bram");
        let rel = ".claude/.gitignore";
        write(
            &root,
            ".claude/skills/loose-ends/SKILL.md",
            "<!-- bram-managed: skill -->\n",
        );
        let brams = String::from_utf8(crate::self_ignore_bytes(
            ".claude",
            &["loose-ends".to_string()],
        ))
        .unwrap();
        write(&root, rel, &brams);
        let plan = run(&root, &state, &[], None, false);
        assert_eq!(step_kind(&plan, rel), Some(StepKind::Remove));
        for mine in ["/my-notes.md", "/skills/mine/", "notes"] {
            write(&root, rel, &format!("{brams}{mine}\n"));
            let plan = run(&root, &state, &[], None, false);
            assert_eq!(step_kind(&plan, rel), Some(StepKind::Keep), "{mine}");
        }
        write(&root, rel, "/.gitignore\n/my-notes.md\n");
        let plan = run(&root, &state, &[], None, false);
        assert_eq!(step_kind(&plan, rel), None, "nothing of Bram's in it");
    }

    #[test]
    fn a_users_antigravity_rule_is_kept_as_setup_keeps_it() {
        let (_s, root) = scratch_repo();
        for (part, body) in [(1, "a"), (2, "b"), (10, "c")] {
            let text = crate::antigravity_rule_header(part, 3) + body;
            write(
                &root,
                &format!(".agents/rules/bram-conventions-{part}.md"),
                &text,
            );
        }
        write(
            &root,
            ".agents/rules/bram-conventions-notes.md",
            "My notes on bram-managed rules\n",
        );
        write(
            &root,
            ".agents/rules/bram-conventions-3.md",
            "Mine, about bram-managed skills\n",
        );
        let plan = run(&root, &root.join(".bram"), &[], None, false);
        let steps: Vec<(&str, bool)> = plan
            .steps
            .iter()
            .map(|s| (s.path.as_str(), s.what.contains("of 3,")))
            .collect();
        assert_eq!(
            steps,
            vec![
                (".agents/rules/bram-conventions-1.md", true),
                (".agents/rules/bram-conventions-2.md", true),
                (".agents/rules/bram-conventions-10.md", true),
            ]
        );
    }

    #[test]
    fn a_file_that_cannot_be_read_is_reported_and_kept() {
        let (_s, root) = scratch_repo();
        let mut latin1 = b"caf\xe9\n".to_vec();
        latin1.extend_from_slice(b"<!-- bram:start -->\n@x\n<!-- bram:end -->\n");
        std::fs::write(root.join("CLAUDE.md"), latin1).unwrap();
        write(&root, ".claude/x", "");
        std::fs::write(root.join(".claude/settings.json"), [0xff, 0xfe]).unwrap();
        let plan = run(&root, &root.join(".bram"), &[], None, false);
        assert_eq!(step_kind(&plan, "CLAUDE.md"), Some(StepKind::Keep));
        assert_eq!(
            step_kind(&plan, ".claude/settings.json"),
            Some(StepKind::Keep)
        );
        assert_eq!(step_kind(&plan, "AGENTS.md"), None, "absent is silent");
    }
}

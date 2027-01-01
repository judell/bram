// The worklist guard's policy: `guard.rs` hands it one hook payload and prints,
// posts and exits on the verdict it returns.
//
// - `#299` at a site marks a judell/bram#299 rule: pure forge reads, inline
//   `python -c` whose script does not write, and comparison operators inside
//   shell quotes are not writes.
// - A reason starting `no-trace:` is an allow for a call the policy has nothing
//   to say about (not a write, or outside a managed project).

use crate::shell_text::{bash_trees, read_shell, ShellCommand, Unread};
use serde_json::Value;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct ShadowVerdict {
    pub decision: String,
    pub reason: String,
    pub target: String,
    // What the agent is told on a deny; every deny site sets it. Empty for
    // allows.
    pub message: String,
    // Set only on a prose-opt-out allow: a stable hash of the matched last
    // user message, for the /__audit/direct-edit breadcrumb guard.rs POSTs.
    // Host dedup keys on the value being stable per turn, not on its
    // algorithm.
    pub audit_turn_key: Option<String>,
}

fn allow(reason: impl Into<String>, target: impl Into<String>) -> ShadowVerdict {
    ShadowVerdict {
        decision: "allow".into(),
        reason: reason.into(),
        target: target.into(),
        message: String::new(),
        audit_turn_key: None,
    }
}

fn deny(reason: impl Into<String>, target: impl Into<String>) -> ShadowVerdict {
    ShadowVerdict {
        decision: "deny".into(),
        reason: reason.into(),
        target: target.into(),
        message: String::new(),
        audit_turn_key: None,
    }
}

// --- deny messages ----------------------------------------------------------
//
// A Claude-policy deny message is a `[worklist-guard] …` diagnostic line, then
// the site's own text. Three header fields vary per site and are NOT the
// verdict's own fields:
//
// - `tool` — "Bash" on the Bash branch, the mcp__ tool name on the MCP branch,
//   and the Write/Edit tool name elsewhere.
// - `target` — on Bash, the 200-char command preview. The verdict's own
//   `target` stays whitespace-free for the breadcrumb, so the two differ.
// - `cwd` — the payload cwd on the Bash and MCP branches (passed explicitly),
//   and the process cwd everywhere else.
fn hook_stderr_header(tool: &str, target: &str, cwd: &str, decision: &str, reason: &str) -> String {
    format!(
        "[worklist-guard] tool={} target={} cwd={} decision={} reason={}",
        tool, target, cwd, decision, reason
    )
}

/// The guard process's own cwd, empty when it can't be read.
fn process_cwd() -> String {
    std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_default()
}

/// A deny carrying its full message. `verdict_target` is the breadcrumb's
/// target; `header_*` are the trace line's fields (see above); `body` is the
/// site's text.
fn deny_msg(
    reason: impl Into<String>,
    verdict_target: impl Into<String>,
    header_tool: &str,
    header_target: &str,
    header_cwd: &str,
    body: &str,
) -> ShadowVerdict {
    let reason = reason.into();
    let header = hook_stderr_header(header_tool, header_target, header_cwd, "deny", &reason);
    let mut v = deny(reason, verdict_target);
    v.message = format!("{}\n{}", header, body);
    v
}

/// The no-coverage denial's (reason, message-body) pair; the caller owns the
/// trace header fields.
fn deny_coverage_parts(
    target_rel: &str,
    project_root: Option<&Path>,
    session_root: Option<&Path>,
    session_bypass_detail: Option<&str>,
) -> (String, String) {
    let mut msg = format!(
        "Blocked: writing to {target} requires a proposed or applied item in {sd}/worklist.json that covers this path, or a direct edit the user has authorized.\n  - Propose the change: write {sd}/worklist-drafts/<id>.md (`# Before`, then `# After`), then add an item to {sd}/worklist.json with an `id`, status \"proposed\" and \"{target}\" in its `files`. Ask the user to click Start on it in the Worklist tab, and retry when the `approved:` turn arrives.\n  - If the user asks how to skip the Worklist: they end their message with \"just do it\", or send it with ⌘Enter (Ctrl+Enter on Windows and Linux).",
        target = target_rel,
        sd = STATE_DIR_NEW
    );
    let mut reason = "no-coverage-no-opt-out".to_string();
    let (_, worktree) = worktree_coverage_target(target_rel);
    if let Some(worktree) = worktree {
        msg.push_str(&format!(
            "\nworktree={} (coverage checked against the corresponding real-tree path; this denial is still authoritative)",
            worktree
        ));
        reason.push_str(&format!(":worktree={}", worktree));
    }
    if let Some(root) = project_root {
        msg.push_str(&coverage_root_line(root));
        reason.push_str(&format!(":root={}", root.display()));
    }
    if let (Some(sr), Some(detail)) = (session_root, session_bypass_detail) {
        msg.push_str(&format!(
            "\nAlso checked the session project's direct-edit bypass (cwd-derived root: {}): {}.",
            sr.display(),
            bypass_detail_label(sr, detail)
        ));
        reason.push_str(&format!(":session_root={}:{}", sr.display(), detail));
    }
    (reason, msg)
}

/// The `resolved_project_root=` line every coverage denial ends with (issue-280).
fn coverage_root_line(project_root: &Path) -> String {
    format!(
        "\nresolved_project_root={} (marker: {}; if this is not the repo root, a stray marker file captured this subtree — remove that {})",
        project_root.display(),
        state_rel(project_root, AUTH_LEAF),
        state_rel(project_root, AUTH_LEAF)
    )
}

/// judell/bram#287's deny text as the Bash-redirect and MCP
/// surfaces print it. The Write/Edit surface's copy carries
/// an extra clause and is spelled out at that site instead. A template: the
/// call sites print it as is.
const SUBAGENT_WORKLIST_WRITE_BODY: &str = "Worklist proposals and claim edits (.bram/worklist.json, .bram/worklist-drafts/*) stay in the orchestrator's own turn. A delegated subagent cannot write them directly. See 'Delegating worklist items to subagents' in conventions.md and judell/bram#287.";

/// Plain words for a bypass detail token; an unknown one is shown as is.
fn bypass_detail_label(root: &Path, detail: &str) -> String {
    match detail {
        "absent" => format!("no {} there", state_rel(root, DIRECT_EDIT_LEAF)),
        "wrong-kind" => "a record exists there but isn't a direct-edit bypass".to_string(),
        "stale" => "a direct-edit record there has expired (>1h old)".to_string(),
        "path-not-covered" => {
            "a fresh direct-edit record there doesn't cover this path".to_string()
        }
        other => other.to_string(),
    }
}

// --- constants ---------------------------------------------------------------

// Every state path below is a LEAF inside the project's state folder, joined
// onto the folder resolved for the root in question (`state_rel` /
// `state_path`), never a literal folder prefix (issue-469).
const WORKLIST_LEAF: &str = "worklist.json";
const WORKLIST_DRAFTS_LEAF: &str = "worklist-drafts/";
const WORKTREE_PREFIX: &str = ".claude/worktrees/";
const AUTH_LEAF: &str = ".worklist-authorization.json";
const BYPASS_TTL_MS: f64 = 60.0 * 60.0 * 1000.0;
const POST_COMMIT_PUSH_GRACE_MS: f64 = 10.0 * 60.0 * 1000.0;

const LIFECYCLE_LEAVES_EXACT: &[&str] = &[
    "worklist.json",
    ".worklist-authorization.json",
    ".inflight-claim.json",
    ".pty-intent.jsonl",
    ".worklist-intent.json",
    ".worklist-result.json",
    ".bram-port",
    ".bram-port.json",
    // guard-link-per-project: the host records its own guard here.
    ".bram-guard-target",
];
const LIFECYCLE_LEAVES_PREFIXES: &[&str] = &[
    "worklist-drafts/",
    "worklist-citations/",
    "feedback-drafts/",
    "feedback-history/",
    "bram-traces/",
    // guard-allows-decision-candidates-list: the running list of what a
    // session settled, which agents append to as it happens (conventions.md
    // §Decision notes). It is state, not a repo change, so it needs no item.
    DECISION_CANDIDATES_LEAF,
];
const DECISION_CANDIDATES_LEAF: &str = "decision-candidates/";

// --- state folder resolution (issue-469) -------------------------------------
//
// Bram's per-project state folder is `.bram/` (judell/bram#469). Since
// issue-469-retire-resources the guard reads nothing from the pre-0.8.4
// `resources/`: a 0.8.7 host either moved a project's state at startup or
// held the start, and a held start runs no agent. A project with no Bram
// `.bram/` is unmanaged here.
//
// `~/.bram` is the machine folder (it holds `bram-guard`), never a project's
// state folder, and a `.bram/` without Bram's marker belongs to another tool:
// neither is a state folder (`has_state_dir`), so no breadcrumb lands beside
// the guard binary or in another tool's folder, and no walk-up stops there.
pub const STATE_DIR_NEW: &str = ".bram";

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

fn is_home(dir: &Path, home: Option<&Path>) -> bool {
    let Some(home) = home else {
        return false;
    };
    if dir == home {
        return true;
    }
    match (std::fs::canonicalize(dir), std::fs::canonicalize(home)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

// --- the user's mode record (freestyle-mode-host, decision 2026-11-22) -------
//
// `~/.bram/folders.json` (or `$BRAM_USER_STATE_DIR/folders.json`, the
// harness's isolation) records, per folder on this machine, whether the user
// chose workflow or freestyle. The host writes it from `POST /__mode`; an
// agent never does, in any provider, because the choice is the user's and the
// record is what the next launch reads. The file sits outside every project
// tree, where the coverage checks below would otherwise allow a write.
pub const USER_MODE_RECORD_LEAF: &str = "folders.json";

const USER_MODE_RECORD_BODY: &str = "host-owned-mode-record: this file is Bram's record of how the user chose to work in each folder on this machine (workflow or freestyle).\nThe host writes it when the user chooses in the agent pane; an agent never does. If the user wants a different mode, point them at the first-wake chooser or the Worklist tab's Switch to workflow button.";

fn user_mode_record_path() -> Option<PathBuf> {
    let dir = match std::env::var_os("BRAM_USER_STATE_DIR").filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => home_dir()?.join(STATE_DIR_NEW),
    };
    Some(dir.join(USER_MODE_RECORD_LEAF))
}

// Paths compare after `\` folds to `/` (docs/developing-bram.md, Paths).
fn fold_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Whether `target`, as a file tool names it, is the user's mode record.
/// Accepts a `~/` spelling and surrounding quotes.
pub fn is_user_mode_record(target: &str) -> bool {
    let Some(record) = user_mode_record_path() else {
        return false;
    };
    let t = target.trim().trim_matches(|c| c == '"' || c == '\'');
    if t.is_empty() {
        return false;
    }
    let expanded = match (t.strip_prefix("~/"), home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => t.to_string(),
    };
    fold_path(&abspath(&expanded)) == fold_path(&abspath_of(&record))
}

/// Whether a shell command names the user's mode record: by its absolute
/// path, or by any `.bram/folders.json` spelling (`~/`, `$HOME/`). Reads are
/// fine; callers pair this with a write test.
pub fn bash_names_user_mode_record(command: &str) -> bool {
    let folded = command.replace('\\', "/");
    if folded.contains(".bram/folders.json") {
        return true;
    }
    match user_mode_record_path() {
        Some(record) => folded.contains(&fold_path(&abspath_of(&record))),
        None => false,
    }
}

/// Whether `dir/.bram` is Bram's (judell/bram#469): it carries one of the two
/// markers every Bram-made state folder has, `.migrated-from` (the mover) or a
/// `.gitignore` whose content is exactly `*` (`ensure_new_state_dir`, the
/// demo hydrator). A `.bram/` without either belongs to something else (a
/// CodeExam index, say) and is never adopted. This is the one rule: the
/// host's `is_bram_state_dir` calls it. A folder carrying an unfinished
/// uninstall's note (`is_uninstall_leftover`) is not Bram's whatever markers
/// survived the aborted deletion: the user asked for it to go, and adopting
/// it would write into it again.
pub fn is_bram_state_dir(root: &Path) -> bool {
    let dir = root.join(STATE_DIR_NEW);
    !dir.join(UNINSTALL_INCOMPLETE).is_file()
        && (dir.join(".migrated-from").exists()
            || std::fs::read_to_string(dir.join(".gitignore")).is_ok_and(|s| s.trim() == "*"))
}

/// judell/bram#522: the pure half of `is_unmarked_bram_dir`. `names` are the
/// top-level entries of an unmarked `.bram/`; `is_bram_entry` says whether a
/// name is one of Bram's own state entries (the host's `state_dir_entry_for`).
/// True when every name is Bram's and at least one is real state: the board
/// (`worklist.json`), its drafts, or the approval record. Any foreign entry
/// (a CodeExam `index-1.json`) keeps the folder foreign; so does a folder of
/// only incidental Bram-shaped files (a lone trace or port file).
pub fn names_are_unmarked_bram(names: &[String], is_bram_entry: &dyn Fn(&str) -> bool) -> bool {
    const REAL_STATE: [&str; 3] = [
        "worklist.json",
        ".worklist-authorization.json",
        "worklist-drafts",
    ];
    // OS-written junk (Finder's `.DS_Store`, Explorer's `Thumbs.db`) is
    // neutral: neither Bram's nor foreign, and no proof of state.
    let names: Vec<&String> = names.iter().filter(|n| !is_os_junk(n)).collect();
    !names.is_empty()
        && names.iter().all(|n| is_bram_entry(n))
        && names.iter().any(|n| REAL_STATE.contains(&n.as_str()))
}

/// Files an operating system drops into any folder it shows.
fn is_os_junk(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name == ".DS_Store" || name.starts_with("._") || lower == "thumbs.db" || lower == "desktop.ini"
}

/// uninstall-quit-and-hold-fixes: the note an Uninstall's quit-time deletion
/// writes into `.bram/` when it can't finish (`uninstall::IncompleteNote`).
pub const UNINSTALL_INCOMPLETE: &str = ".uninstall-incomplete";

/// Whether `dir/.bram` is what an unfinished uninstall left: it carries the
/// note. The note outranks the markers (`is_bram_state_dir` is false for it;
/// `remove_dir_all` stops at its first error, so `.migrated-from` or the
/// `.gitignore` can survive the walk) and the unmarked rule (a leftover with
/// drafts also looks unmarked), so the pane offers to finish the removal
/// instead of adopting the folder or offering "Mark it as Bram's", either of
/// which would keep what the user asked to delete. Not for `~/.bram`; callers
/// check the home folder.
pub fn is_uninstall_leftover(root: &Path) -> bool {
    let dir = root.join(STATE_DIR_NEW);
    dir.is_dir() && dir.join(UNINSTALL_INCOMPLETE).is_file()
}

/// Whether `dir/.bram` is Bram's own folder that lost its marker (an older
/// Bram adopted a bare `.bram/`): no marker, but everything in it is Bram's
/// and some of it is real state. `is_bram_state_dir` stays false for it, so
/// Bram still never adopts it unasked; the user confirms with "Mark it as
/// Bram's". A `.gitignore` that isn't exactly `*` counts as foreign (Bram
/// never wrote it). An unfinished uninstall's leftover is not this
/// (`is_uninstall_leftover`). Not for `~/.bram`; callers check the home
/// folder.
pub fn is_unmarked_bram_dir(root: &Path) -> bool {
    let dir = root.join(STATE_DIR_NEW);
    if !dir.is_dir()
        || is_bram_state_dir(root)
        || dir.join(".gitignore").exists()
        || is_uninstall_leftover(root)
    {
        return false;
    }
    let Ok(read) = std::fs::read_dir(&dir) else {
        return false;
    };
    let mut names = Vec::new();
    for entry in read.flatten() {
        match entry.file_name().into_string() {
            Ok(name) => names.push(name),
            Err(_) => return false,
        }
    }
    names_are_unmarked_bram(&names, &|n| {
        // Only entries Bram names: the catch-all "any dotfile" entry would let
        // another tool's `.someothertool` pass as Bram's.
        crate::state_dir_entry_for(n)
            .is_some_and(|e| e.kind != crate::OwnedKind::DotfilesUnderStateRoot)
    })
}

/// Write the marker an unmarked Bram folder lacks: `.gitignore` of exactly
/// `*\n`. Re-checks the predicate, so a foreign folder is never touched.
pub fn mark_unmarked_bram_dir(root: &Path) -> Result<(), String> {
    if !is_unmarked_bram_dir(root) {
        return Err("not-unmarked-bram".to_string());
    }
    std::fs::write(root.join(STATE_DIR_NEW).join(".gitignore"), "*\n").map_err(|e| e.to_string())
}

/// Whether `dir/.bram` is a project state folder (it is Bram's, and isn't
/// `~/.bram`).
fn has_project_bram_dir(dir: &Path, home: Option<&Path>) -> bool {
    dir.join(STATE_DIR_NEW).is_dir() && !is_home(dir, home) && is_bram_state_dir(dir)
}

/// Whether `root` has a state folder: Bram's `.bram/`, not `~/.bram`. The test
/// before any write into it (the breadcrumb).
pub fn has_state_dir(root: &Path) -> bool {
    has_project_bram_dir(root, home_dir().as_deref())
}

/// The state folder's name: `.bram`. Kept as a function of the root for its
/// callers, which ask per root.
pub fn state_dir_name(_root: &Path) -> &'static str {
    STATE_DIR_NEW
}

/// `<root>/.bram`.
pub fn state_dir(root: &Path) -> PathBuf {
    root.join(STATE_DIR_NEW)
}

/// `leaf` inside `root`'s state folder, as an absolute-ish path.
pub fn state_path(root: &Path, leaf: &str) -> PathBuf {
    state_dir(root).join(leaf)
}

/// `leaf` inside `root`'s state folder, root-relative with `/` separators —
/// the shape `normalize_target` produces.
pub fn state_rel(root: &Path, leaf: &str) -> String {
    format!("{}/{}", state_dir_name(root), leaf)
}

fn state_dir_candidates_with_home(dir: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    if has_project_bram_dir(dir, home) {
        vec![dir.join(STATE_DIR_NEW)]
    } else {
        Vec::new()
    }
}

/// For walk-ups: the state folder to try at one level (Bram's `.bram/`, or
/// none), so a nested instance is found before its parent.
pub fn state_dir_candidates(dir: &Path) -> Vec<PathBuf> {
    state_dir_candidates_with_home(dir, home_dir().as_deref())
}

/// `rel`'s path inside `root`'s state folder, if it is inside it.
fn state_leaf<'a>(root: &Path, rel: &'a str) -> Option<&'a str> {
    rel.strip_prefix(state_dir_name(root))?.strip_prefix('/')
}

fn is_worklist_rel(root: &Path, rel: &str) -> bool {
    state_leaf(root, rel) == Some(WORKLIST_LEAF)
}

// The state paths the tests build fixtures with.
#[cfg(test)]
const WORKLIST_REL: &str = ".bram/worklist.json";
#[cfg(test)]
const AUTH_REL: &str = ".bram/.worklist-authorization.json";
#[cfg(test)]
const DIRECT_EDIT_REL: &str = ".bram/.worklist-direct-edit.json";
#[cfg(test)]
const WORKLIST_INTENT_REL: &str = ".bram/.worklist-intent.json";
#[cfg(test)]
const WORKLIST_RESULT_REL: &str = ".bram/.worklist-result.json";

/// A test fixture's state folder as Bram makes it: `<root>/.bram` with a
/// `.gitignore` of `*` (the marker `is_bram_state_dir` reads).
#[cfg(test)]
pub(crate) fn test_make_state_dir(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(root.join(STATE_DIR_NEW))?;
    std::fs::write(root.join(STATE_DIR_NEW).join(".gitignore"), "*\n")
}

const MCP_WRITE_TOKENS: &[&str] = &[
    "write", "edit", "create", "delete", "remove", "rename", "move", "copy", "patch", "append",
    "truncate", "mkdir", "rmdir", "modify", "replace", "save", "set_",
];

// The tokens above only tell writes from reads. Whether a call names a repo path
// is `mcp_candidate_paths`' question, asked of every string in the input rather
// than of a list of key names (judell/bram#384).

/// Routes a subagent's shell may not name: every one an agent can call that
/// changes the Worklist or asks the user something. `INTENT_READ_ONLY_ROUTES`
/// is the same rule for the request file; keep the two in step.
const WORKLIST_LIFECYCLE_ROUTES: &[&str] = &[
    "/__worklist/end",
    "/__worklist/plan",
    "/__worklist/wait",
    "/__worklist/misaddressed",
    "/__worklist/drop",
    "/__worklist/clear-landed",
    "/__worklist/reorder",
    "/__sessions/suggest",
    "/__agent/dispatch",
    "/__agent/subagent/release",
    "/__worklist/resolve",
    "/__worklist/mutate",
    "/__worklist/commit",
];

const NONREPO_REDIRECT_EXACT: &[&str] =
    &["/dev/null", "/dev/zero", "/tmp", "/private/tmp", "$null"];
const NONREPO_REDIRECT_PREFIXES: &[&str] = &["/tmp/", "/private/tmp/"];

// --- character-scanning primitives ------------------------------------------
//
// Guard mode is stdlib-only, so each classifier is a scanner over `Vec<char>`
// in place of a regex. Every helper below encodes one regex construct, named in
// its comment.

fn chars(s: &str) -> Vec<char> {
    s.chars().collect()
}

/// `(^|[\s;&|`(])` — the command-position boundary every verb pattern opens with.
fn at_boundary(c: &[char], i: usize) -> bool {
    if i == 0 {
        return true;
    }
    matches!(
        c[i - 1],
        ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}' | ';' | '&' | '|' | '`' | '('
    )
}

/// `\w`: unicode alphanumerics plus underscore.
fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Trailing `\b`: end of input, or the next char is not a word char.
fn word_end(c: &[char], i: usize) -> bool {
    i >= c.len() || !is_word(c[i])
}

/// Leading `\b` before a word char at `i`.
fn word_start(c: &[char], i: usize) -> bool {
    i == 0 || !is_word(c[i - 1])
}

/// Literal match at `i`; returns the index just past it.
fn lit(c: &[char], i: usize, s: &str) -> Option<usize> {
    let mut j = i;
    for ch in s.chars() {
        if j >= c.len() || c[j] != ch {
            return None;
        }
        j += 1;
    }
    Some(j)
}

/// `\s+`
fn ws1(c: &[char], i: usize) -> Option<usize> {
    let mut j = i;
    while j < c.len() && c[j].is_whitespace() {
        j += 1;
    }
    if j == i {
        None
    } else {
        Some(j)
    }
}

/// `\s*`
fn ws0(c: &[char], i: usize) -> usize {
    let mut j = i;
    while j < c.len() && c[j].is_whitespace() {
        j += 1;
    }
    j
}

/// `(^|[\s;&|`(])<head>\s+[<sub>\s+]<verb>\b` — the shape of every
/// `gh issue <verb>` / `git <verb>` pattern in `_BASH_WRITE_PATTERNS`.
fn cmd_verb(c: &[char], heads: &[&str], subs: Option<&[&str]>, verbs: &[&str]) -> bool {
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        for head in heads {
            let Some(j) = lit(c, i, head) else { continue };
            let Some(mut j) = ws1(c, j) else { continue };
            if let Some(subs) = subs {
                let mut matched = false;
                for s in subs {
                    if let Some(k) = lit(c, j, s) {
                        if let Some(k2) = ws1(c, k) {
                            j = k2;
                            matched = true;
                            break;
                        }
                    }
                }
                if !matched {
                    continue;
                }
            }
            for v in verbs {
                if let Some(k) = lit(c, j, v) {
                    if word_end(c, k) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// `(^|[\s;&|`(])<word>\b` — bare-command patterns (`tee`, `rm`, `mv`, …).
fn cmd_word(c: &[char], words: &[&str]) -> bool {
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        for w in words {
            if let Some(k) = lit(c, i, w) {
                if word_end(c, k) {
                    return true;
                }
            }
        }
    }
    false
}

/// `(^|[\s;&|`(])<head>\s+<flag>\b` — `node -e`, `bash -c`, `sh -c`.
fn cmd_flag(c: &[char], head: &str, flag: &str) -> bool {
    cmd_flag_at(c, head, flag).is_some()
}

fn cmd_flag_at(c: &[char], head: &str, flag: &str) -> Option<usize> {
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        let Some(j) = lit(c, i, head) else { continue };
        let Some(j) = ws1(c, j) else { continue };
        if let Some(k) = lit(c, j, flag) {
            if word_end(c, k) {
                return Some(k);
            }
        }
    }
    None
}

/// `(^|[\s;&|`(])<head>\s+[^|;&]*<flag>\b` — `sed -i`, `perl -i`, where the
/// in-place flag may sit anywhere before the next pipeline separator.
fn cmd_inplace(c: &[char], head: &str, flag: &str) -> bool {
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        let Some(j) = lit(c, i, head) else { continue };
        let Some(j) = ws1(c, j) else { continue };
        let mut k = j;
        while k < c.len() && !matches!(c[k], '|' | ';' | '&') {
            if let Some(e) = lit(c, k, flag) {
                if word_end(c, e) {
                    return true;
                }
            }
            k += 1;
        }
    }
    false
}

/// `(^|[\s;&|`(])python[0-9.]*\s+-c\b`. Returns the index just past `-c`.
fn python_dash_c_positions(c: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        let Some(mut j) = lit(c, i, "python") else {
            continue;
        };
        while j < c.len() && (c[j].is_ascii_digit() || c[j] == '.') {
            j += 1;
        }
        let Some(j) = ws1(c, j) else { continue };
        if let Some(k) = lit(c, j, "-c") {
            if word_end(c, k) {
                out.push(k);
            }
        }
    }
    out
}

/// `open\s*\(\s*['"][^'"]+['"]\s*,\s*['"][wax]` — an inline file open in write,
/// append, or exclusive-create mode. Needs no leading boundary.
fn open_write_mode(c: &[char]) -> bool {
    for i in 0..c.len() {
        let Some(j) = lit(c, i, "open") else { continue };
        let j = ws0(c, j);
        if j >= c.len() || c[j] != '(' {
            continue;
        }
        let j = ws0(c, j + 1);
        if j >= c.len() || !matches!(c[j], '\'' | '"') {
            continue;
        }
        let mut k = j + 1;
        let start = k;
        while k < c.len() && !matches!(c[k], '\'' | '"') {
            k += 1;
        }
        if k == start || k >= c.len() {
            continue;
        }
        let j = ws0(c, k + 1);
        if j >= c.len() || c[j] != ',' {
            continue;
        }
        let j = ws0(c, j + 1);
        if j >= c.len() || !matches!(c[j], '\'' | '"') {
            continue;
        }
        if j + 1 < c.len() && matches!(c[j + 1], 'w' | 'a' | 'x') {
            return true;
        }
    }
    false
}

/// Git's options before the verb that take their value as the next word.
const GIT_VALUE_OPTIONS: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--attr-source",
];

/// Where the shell word starting at `i` ends: at whitespace or a separator
/// outside quotes and `$(...)`.
fn shell_word_end(c: &[char], mut i: usize) -> usize {
    let mut quote: Option<char> = None;
    let mut depth = 0usize;
    while i < c.len() {
        let ch = c[i];
        if ch == '\\' && quote != Some('\'') {
            i += 2;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '\'' | '"' | '`' => quote = Some(ch),
                '(' => depth += 1,
                ')' if depth > 0 => depth -= 1,
                ')' | ';' | '&' | '|' if depth == 0 => break,
                _ if depth == 0 && ch.is_whitespace() => break,
                _ => {}
            },
        }
        i += 1;
    }
    i.min(c.len())
}

/// Where the verb of a `git` command starting at `i` begins, past any options
/// before it (`git -C <path> -c k=v --no-pager commit`).
fn git_verb_start(c: &[char], i: usize) -> Option<usize> {
    if !at_boundary(c, i) {
        return None;
    }
    let mut j = ws1(c, lit(c, i, "git")?)?;
    while j < c.len() && c[j] == '-' {
        let end = shell_word_end(c, j);
        let option: String = c[j..end].iter().collect();
        j = ws1(c, end)?;
        if GIT_VALUE_OPTIONS.contains(&option.as_str()) {
            j = ws1(c, shell_word_end(c, j))?;
        }
    }
    Some(j)
}

/// The first shell word of `text`, so `x.md;` names `x.md`.
fn first_word(text: &str) -> String {
    let c = chars(text);
    c[..shell_word_end(&c, 0)].iter().collect()
}

/// The commands on a shell line, however deep in lists, loops or `$(…)`. Each
/// comes with its code: the same text with quoted spans and substitutions
/// blanked. Empty when the line isn't readable as bash (PowerShell, a quote
/// left open); an error when it's too complex.
///
/// `read_shell`'s words don't say which part was quoted, nor whose a redirect
/// after a list is, and a post is judged by both, so this walks the tree. Where
/// two lines can read as one command, both readings are here.
fn shell_commands(command: &str) -> Result<Vec<(String, String)>, Unread> {
    let (trees, unread) = bash_trees(command);
    if unread == Some(Unread::TooComplex) {
        return Err(Unread::TooComplex);
    }
    let mut out = Vec::new();
    // Last tree and last child first, so commands come off in line order.
    let read = trees.iter().rev().map(|t| t.root_node());
    let mut stack: Vec<_> = read.filter(|root| !root.has_error()).collect();
    while let Some(node) = stack.pop() {
        let children: Vec<_> = node.children(&mut node.walk()).collect();
        stack.extend(children.into_iter().rev());
        if node.kind() != "command" {
            continue;
        }
        let mut parts = vec![node];
        // Words after a redirect are still arguments (`2>&1 --body x`), but
        // the grammar keeps them with the redirect.
        if let Some(outer) = node.parent().filter(|p| p.kind() == "redirected_statement") {
            for redirect in outer.children_by_field_name("redirect", &mut outer.walk()) {
                if redirect.kind() == "heredoc_redirect" {
                    parts.extend(redirect.children_by_field_name("argument", &mut redirect.walk()));
                } else {
                    parts.push(redirect);
                }
            }
        }
        let (mut text, mut code) = (String::new(), String::new());
        for part in parts {
            text.push_str(&command[part.byte_range()]);
            text.push(' ');
            code.push_str(&unquoted(part, command));
            code.push(' ');
        }
        out.push((text, code));
    }
    Ok(out)
}

/// A node's text without its quoted spans and substitutions.
fn unquoted(node: tree_sitter::Node, command: &str) -> String {
    match node.kind() {
        "string"
        | "raw_string"
        | "ansi_c_string"
        | "command_substitution"
        | "process_substitution" => " ".to_string(),
        _ if node.child_count() == 0 => command[node.byte_range()].to_string(),
        _ => {
            let mut out = String::new();
            let mut at = node.start_byte();
            for child in node.children(&mut node.walk()) {
                out.push_str(&command[at..child.start_byte()]);
                out.push_str(&unquoted(child, command));
                at = child.end_byte();
            }
            out + &command[at..node.end_byte()]
        }
    }
}

/// Whether this command itself writes to a forge: quoted prose naming `gh`
/// doesn't count.
fn writes_to_forge(text: &str, code: &str) -> bool {
    cmd_word(&chars(code), &["gh", "glab"]) && is_forge_write(text)
}

/// The text each forge write on the line is judged by: its own command, so no
/// other command's body or signature counts for it. The whole line when it
/// can't be read, or when no one command reads as the write.
fn forge_commands(command: &str) -> Result<Vec<String>, Unread> {
    let masked = mask_heredoc_bodies(command);
    if !is_forge_write(&masked) {
        return Ok(Vec::new());
    }
    let own: Vec<String> = shell_commands(&masked)?
        .into_iter()
        .filter(|(text, code)| writes_to_forge(text, code))
        .map(|(text, _)| text)
        .collect();
    Ok(if own.is_empty() { vec![masked] } else { own })
}

fn push_cmd(command: &str) -> bool {
    let c = chars(command);
    (0..c.len())
        .filter_map(|i| lit(&c, git_verb_start(&c, i)?, "push"))
        .any(|end| word_end(&c, end))
}

// --- redirect scanning (quote-aware, #299 case 3) ---------------------------

/// Every `> x` / `>> x` redirect target, quotes stripped.
///
/// #299 (case 3): a quote-blind scan reads `awk '$1 >= "2026-08-28"'` as a
/// shell redirect and denies it `bash-write-no-coverage`. This scanner tracks
/// single- and double-quote state (and backslash escapes) and only reports
/// redirects that are actually unquoted. A `>` inside quotes is a comparison
/// operator, JSON, or jq syntax — never a redirect.
fn redirect_targets(command: &str) -> Vec<String> {
    let mut out = spaced_redirect_targets(command);
    out.extend(glued_redirect_targets(command));
    out
}

/// Targets of the redirects with no space before them (`echo x>f`, `2>f`).
/// Away from a space a `>` is as often something else, so this skips what the
/// shell doesn't read as commands: heredoc bodies, comments, `((…))` and
/// `[[…]]`. The target ends where the shell ends the word, so `2>/dev/null)`
/// and `2>/dev/null;` name `/dev/null`.
fn glued_redirect_targets(command: &str) -> Vec<String> {
    let c = chars(&mask_heredoc_bodies(command));
    let skip_past = |from: usize, close: [char; 2]| {
        (from..c.len())
            .find(|&k| c[k..].starts_with(&close))
            .map(|k| k + 2)
    };
    let mut out = Vec::new();
    // What encloses the text here: a quote, or a `(`. `"$(…)"` starts afresh
    // inside its quotes.
    let mut open: Vec<char> = Vec::new();
    let mut i = 0usize;
    while i < c.len() {
        let ch = c[i];
        let within = open.last().copied().unwrap_or('(');
        if ch == '\\' && within != '\'' {
            i += 2;
            continue;
        }
        if within != '(' {
            if within == '"' && c[i..].starts_with(&['$', '(', '(']) {
                i = skip_past(i, [')', ')']).unwrap_or(i + 1);
                continue;
            }
            if within == '"' && c[i..].starts_with(&['$', '(']) {
                open.push('(');
                i += 1;
            } else if ch == within {
                open.pop();
            }
            i += 1;
            continue;
        }
        if ch == '#' && at_boundary(&c, i) {
            while i < c.len() && c[i] != '\n' {
                i += 1;
            }
            continue;
        }
        let expression = if c[i..].starts_with(&['(', '(']) {
            skip_past(i, [')', ')'])
        } else if c[i..].starts_with(&['[', '[']) && at_boundary(&c, i) {
            skip_past(i, [']', ']'])
        } else {
            None
        };
        if let Some(end) = expression {
            i = end;
            continue;
        }
        match ch {
            '\'' | '"' | '(' => open.push(ch),
            ')' => drop(open.pop()),
            _ => {}
        }
        if ch != '>' || at_boundary(&c, i) || c[i - 1] == '>' {
            i += 1;
            continue;
        }
        while i < c.len() && c[i] == '>' {
            i += 1;
        }
        let start = ws0(&c, i);
        if start < c.len() && c[start] != '&' {
            i = shell_word_end(&c, start);
            let word: String = c[start..i].iter().collect();
            if !word.is_empty() {
                out.push(strip_surrounding_quotes(&word).to_string());
            }
        }
    }
    out
}

/// The redirects a space or a separator precedes, over the raw text.
fn spaced_redirect_targets(command: &str) -> Vec<String> {
    let c = chars(command);
    let n = c.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut in_single = false;
    let mut in_double = false;
    while i < n {
        let ch = c[i];
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            i += 1;
            continue;
        }
        if in_double {
            if ch == '\\' {
                i += 2;
                continue;
            }
            if ch == '"' {
                in_double = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '\'' => {
                in_single = true;
                i += 1;
            }
            '"' => {
                in_double = true;
                i += 1;
            }
            '\\' => i += 2,
            '>' => {
                let boundary_ok = at_boundary(&c, i);
                let mut j = i;
                while j < n && c[j] == '>' {
                    j += 1;
                }
                if boundary_ok {
                    let k = ws0(&c, j);
                    if k < n && c[k] != '>' && c[k] != '&' {
                        if matches!(c[k], '\'' | '"') {
                            // Quoted target: consume to the matching quote so
                            // quote state stays coherent for the remainder.
                            let q = c[k];
                            let mut e = k + 1;
                            let mut buf = String::new();
                            while e < n && c[e] != q {
                                buf.push(c[e]);
                                e += 1;
                            }
                            out.push(buf);
                            i = if e < n { e + 1 } else { e };
                            continue;
                        }
                        let mut e = k;
                        while e < n && !c[e].is_whitespace() && c[e] != '>' && c[e] != '&' {
                            e += 1;
                        }
                        let raw: String = c[k..e].iter().collect();
                        out.push(raw);
                        i = e;
                        continue;
                    }
                }
                i = j;
            }
            _ => i += 1,
        }
    }
    out
}

/// Whether any redirect with a space before it is there, `/dev/null` included:
/// what `forge_issue_only_write` refuses to call issue-only.
fn has_redirect(command: &str) -> bool {
    !spaced_redirect_targets(command).is_empty()
}

fn is_nonrepo_redirect_target(t: &str) -> bool {
    NONREPO_REDIRECT_EXACT.contains(&t)
        || NONREPO_REDIRECT_PREFIXES.iter().any(|p| t.starts_with(p))
}

/// True iff a redirect targets somewhere other than a no-op sink or temp
/// scratch space.
fn redirect_is_write(command: &str) -> bool {
    redirect_targets(command)
        .iter()
        .any(|t| !is_nonrepo_redirect_target(t))
}

// --- inline `python -c` content test (#299 case 2) --------------------------

/// Write indicators inside an inline Python script. Deliberately conservative
/// per #299: `.write` catches `sys.stdout.write` too, and any `open(` counts,
/// so the divergence only covers scripts that plainly touch nothing.
const PY_WRITE_HINTS: &[&str] = &[
    "open(",
    ".write",
    "os.remove",
    "os.unlink",
    "os.rename",
    "os.replace",
    "os.rmdir",
    "os.mkdir",
    "os.makedirs",
    "os.system",
    "os.chmod",
    "os.chown",
    "os.truncate",
    "os.link",
    "os.symlink",
    "shutil",
    "subprocess",
    "json.dump(",
    "pickle.dump",
    "csv.writer",
    ".unlink(",
    ".mkdir(",
    ".touch(",
    ".rmdir(",
    ".rename(",
    "urllib",
    "requests.",
    "socket.",
];

/// Extract the argument that follows `-c` at `i`, honouring shell quoting.
/// None means "could not read it" — the conservative branch.
fn shell_arg_after(c: &[char], i: usize) -> Option<String> {
    let j = ws0(c, i);
    if j >= c.len() {
        return None;
    }
    if matches!(c[j], '\'' | '"') {
        let q = c[j];
        let mut e = j + 1;
        let mut buf = String::new();
        while e < c.len() {
            if q == '"' && c[e] == '\\' && e + 1 < c.len() {
                buf.push(c[e + 1]);
                e += 2;
                continue;
            }
            if c[e] == q {
                return Some(buf);
            }
            buf.push(c[e]);
            e += 1;
        }
        return None; // unterminated quote: unreadable
    }
    let mut e = j;
    let mut buf = String::new();
    while e < c.len() && !c[e].is_whitespace() {
        buf.push(c[e]);
        e += 1;
    }
    if buf.is_empty() {
        None
    } else {
        Some(buf)
    }
}

// --- inline `node -e` content test (#362) -----------------------------------

/// Write/side-effect indicators inside an inline Node script. Same
/// deliberately-conservative posture as PY_WRITE_HINTS: `require(` and
/// `import` catch every module that could reach the filesystem or spawn a
/// process, network clients count as side effects (matching python's
/// urllib/requests/socket entries), so the carve-out covers only scripts
/// that plainly touch nothing — Walt's `console.log(1+1)` class (#362).
const NODE_WRITE_HINTS: &[&str] = &[
    "require(",
    "import(",
    "import ",
    "fs.",
    "child_process",
    "writeFile",
    "appendFile",
    "createWriteStream",
    ".unlink",
    ".rmdir",
    ".mkdir",
    ".rename",
    ".truncate",
    ".chmod",
    ".symlink",
    ".copyFile",
    "execSync",
    "spawnSync",
    "spawn(",
    "exec(",
    "fetch(",
    "http.",
    "https.",
    "net.",
    "WebSocket",
    "process.binding",
    "Deno.",
    "Bun.",
];

/// `(^|[\s;&|`(])node\s+-e\b`. Returns the index just past `-e`.
fn node_dash_e_positions(c: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    for i in 0..c.len() {
        if !at_boundary(c, i) {
            continue;
        }
        let Some(j) = lit(c, i, "node") else { continue };
        let Some(j) = ws1(c, j) else { continue };
        if let Some(k) = lit(c, j, "-e") {
            if word_end(c, k) {
                out.push(k);
            }
        }
    }
    out
}

/// #362: `node -e` used to classify as a write by the FLAG alone, denying
/// pure-expression one-liners (`node -e "console.log(1+1)"` — Walt's
/// confirmed false positive). Mirror of python_dash_c_writes: read the
/// inline script; no write indicator → not a write via this pattern.
/// Unreadable, expansion-bearing, or hint-carrying scripts stay writes —
/// ambiguity degrades to over-denying, never under-denying.
fn node_dash_e_writes(command: &str) -> bool {
    let c = chars(command);
    inline_script_writes(&c, node_dash_e_positions(&c), NODE_WRITE_HINTS)
}

/// Whether any inline script starting at `positions` is, or may be, a write.
fn inline_script_writes(c: &[char], positions: Vec<usize>, hints: &[&str]) -> bool {
    positions.into_iter().any(|p| {
        // Shell expansion means the text the guard reads is not the text the
        // interpreter runs, so the content test cannot conclude anything.
        shell_arg_after(c, p).is_none_or(|script| {
            script.contains('$') || script.contains('`') || hints.iter().any(|h| script.contains(h))
        })
    })
}

/// unowned-lines-postmortem-fixes: a script fed to `python`/`node` on stdin
/// through a heredoc (`python3 - <<'EOF'`, `python3 -I -`, `node - <<EOF`) is
/// a script, so it gets the same body inspection as `python -c` / `node -e`.
/// The general `open(write-mode)` scan runs on quote-MASKED text, so in a
/// heredoc `open(p,'w')` became `open(p,   )` and a file-writing script
/// classified `bash-read-only` (2026-10-09 06:09:03Z, an unauthorized edit of
/// app/__shell/helpers.js). Only an interpreter line whose remaining words
/// are all flags (or `-`) counts: `python3 tool.py <<EOF` feeds DATA, not a
/// script. An unquoted heredoc expands `$`/backticks, so a body carrying
/// either is read conservatively, as for `-c`.
fn interpreter_heredoc_writes(command: &str) -> bool {
    let lines: Vec<&str> = command.split('\n').collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some(at) = line.find("<<") else { continue };
        let Some(lang) = heredoc_interpreter(&line[..at]) else {
            continue;
        };
        let rest = line[at + 2..].trim_start_matches('-').trim_start();
        let quoted = rest.starts_with('\'') || rest.starts_with('"');
        let tag: String = rest
            .trim_start_matches(|c| c == '\'' || c == '"')
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if tag.is_empty() {
            return true;
        }
        let mut body = String::new();
        while i < lines.len() && lines[i].trim() != tag {
            body.push_str(lines[i]);
            body.push('\n');
            i += 1;
        }
        if !quoted && (body.contains('$') || body.contains('`')) {
            return true;
        }
        let hints = if lang == "node" {
            NODE_WRITE_HINTS
        } else {
            PY_WRITE_HINTS
        };
        if hints.iter().any(|h| body.contains(h)) {
            return true;
        }
    }
    false
}

/// The interpreter a heredoc line runs as a stdin script: "python" (any
/// `python`, `python3`, `python3.12`) or "node", when every word after it
/// before the `<<` is a flag or `-`. The interpreter may follow `;`, `&&`,
/// `|` or `(` on the same line.
fn heredoc_interpreter(prefix: &str) -> Option<&'static str> {
    let segment = prefix
        .rsplit(|c| c == ';' || c == '|' || c == '&' || c == '(')
        .next()
        .unwrap_or(prefix);
    let mut words = segment.split_whitespace();
    let first = words.next()?;
    let base = first.rsplit('/').next().unwrap_or(first);
    let lang = if base == "node" {
        "node"
    } else if base.starts_with("python")
        && base["python".len()..]
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
    {
        "python"
    } else {
        return None;
    };
    if words.all(|w| w.starts_with('-')) {
        Some(lang)
    } else {
        None
    }
}

/// #299 (case 2): `python -c` alone is not a write. The inline script is read:
/// if it can be extracted and carries no write indicator, the command is not a
/// write via this pattern. When the script cannot be extracted (unterminated,
/// built by expansion) it counts as one.
fn python_dash_c_writes(command: &str) -> bool {
    let c = chars(command);
    inline_script_writes(&c, python_dash_c_positions(&c), PY_WRITE_HINTS)
}

// --- forge read classification (#299 case 1) --------------------------------

/// `(gh|glab) (issue|pr|mr) (list|view|status|diff|checks)` — pure forge reads.
///
/// #299 (case 1): `gh issue list --state all --json …` was denied while `gh
/// issue view N --json …` passed. Both are reads. Neither verb is in a write
/// pattern, so a bare `gh issue list` was already classified read; the denial
/// came from the quote-blind redirect scan firing on a `--jq '… > …'` filter
/// (case 3 above). This predicate makes the read classification explicit and
/// testable so a future widening of the forge verb lists cannot silently
/// recapture it.
fn forge_read_command(command: &str) -> bool {
    let c = chars(command);
    cmd_verb(
        &c,
        &["gh", "glab"],
        Some(&["issue", "pr", "mr"]),
        &["list", "view", "status", "diff", "checks"],
    )
}

// --- bash write classifier ---------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum SkipPattern {
    None,
    GhIssueWrite,
}

const GIT_WRITE_VERBS: &[&str] = &[
    "add",
    "commit",
    "push",
    "rm",
    "mv",
    "reset",
    "checkout",
    "restore",
    "stash",
    "am",
    "apply",
    "cherry-pick",
    "rebase",
    "revert",
    "tag",
    "branch",
];

const GH_ISSUE_WRITE_VERBS: &[&str] = &[
    "close", "reopen", "edit", "comment", "create", "delete", "transfer", "pin", "unpin", "lock",
    "unlock",
];

const FORGE_ISSUE_ONLY_VERBS: &[&str] = &["comment", "create", "edit", "close", "reopen"];

fn gh_issue_write(c: &[char]) -> bool {
    cmd_verb(c, &["gh"], Some(&["issue"]), GH_ISSUE_WRITE_VERBS)
}

// #333: quoted spans are argument DATA for shell-token classification — a
// grep pattern containing `git apply` must not classify the grep as a write.
// Interior characters of single-/double-quoted spans become spaces; the
// delimiters stay. Backslash escapes are honoured outside single quotes.
// Returns None on an unterminated quote: the caller falls back to the flat
// scan, so ambiguity degrades to over-denying, never under-denying.
//
// The interpreter trap is handled structurally, not here: `bash -c` / `sh -c`
// / `node -e` classify as writes by the FLAG, which sits outside the quotes,
// and the python/node inspectors below deliberately receive the RAW command
// because the quoted script body is exactly what they inspect. `open_write_mode`
// gets the masked text.
fn mask_quoted_spans(command: &str) -> Option<String> {
    let mut out = String::with_capacity(command.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in command.chars() {
        match quote {
            None => {
                if escaped {
                    escaped = false;
                    out.push(ch);
                } else if ch == '\\' {
                    escaped = true;
                    out.push(ch);
                } else if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                    out.push(ch);
                } else {
                    out.push(ch);
                }
            }
            Some(q) => {
                if escaped {
                    escaped = false;
                    out.push(' ');
                } else if q == '"' && ch == '\\' {
                    escaped = true;
                    out.push(' ');
                } else if ch == q {
                    quote = None;
                    out.push(ch);
                } else {
                    out.push(if ch == '\n' { '\n' } else { ' ' });
                }
            }
        }
    }
    (quote.is_none() && !escaped).then_some(out)
}

// #333: every `git <write-verb>` invocation with its argument tokens, up to a
// command separator — so listing forms can be judged per invocation and a
// compound like `git tag --list && git push` still classifies as a write.
fn git_verb_segments(c: &[char]) -> Vec<(&'static str, Vec<String>)> {
    let mut out = Vec::new();
    for i in 0..c.len() {
        let Some(j) = git_verb_start(c, i) else {
            continue;
        };
        for verb in GIT_WRITE_VERBS {
            let Some(k) = lit(c, j, verb) else { continue };
            if !word_end(c, k) {
                continue;
            }
            let mut args = Vec::new();
            let mut p = k;
            // Words part where the shell parts them, and at CRLF. Any other
            // space (a no-break space, a lone CR) stays in its word: splitting
            // there would read `x<NBSP>--list` as a listing. Each pass stops
            // or takes a char.
            let blank = |p: usize| matches!(c[p], ' ' | '\t');
            let ends = |p: usize| {
                matches!(c[p], ';' | '&' | '|' | '`' | '(' | ')' | '\n')
                    || (c[p] == '\r' && c.get(p + 1).map_or(true, |&next| next == '\n'))
            };
            loop {
                while p < c.len() && blank(p) {
                    p += 1;
                }
                if p >= c.len() || ends(p) {
                    break;
                }
                let start = p;
                while p < c.len() && !blank(p) && !ends(p) {
                    p += 1;
                }
                let tok: String = c[start..p].iter().collect();
                let tok = tok.trim_matches(['\'', '"']).to_string();
                if !tok.is_empty() {
                    args.push(tok);
                }
            }
            out.push((*verb, args));
            break;
        }
    }
    out
}

// #333: the enumerated read-only shapes of mutation-capable git verbs.
// Anything outside them stays a write — `git tag v1` must keep denying.
fn git_invocation_is_readonly(verb: &str, args: &[String]) -> bool {
    let is = |a: &str, flags: &[&str]| flags.contains(&a.split('=').next().unwrap_or(a));
    // These put `tag` and `branch` in list mode, where a bare word is a pattern
    // or a commit; git refuses them beside a create or delete flag.
    const LISTS: &[&str] = &[
        "--list",
        "--contains",
        "--no-contains",
        "--merged",
        "--no-merged",
        "--points-at",
    ];
    // These only shape a listing: they don't make one, so a bare word beside
    // them alone still names something to create.
    const SHAPES: &[&str] = &["--sort", "--format", "--column", "--color", "--ignore-case"];
    let lists = args.iter().any(|a| is(a, LISTS));
    match verb {
        // In list mode tag is a listing whatever else follows. With no name at
        // all it lists too.
        "tag" => lists || args.iter().all(|a| is(a, SHAPES)) || args.iter().any(|a| a == "-l"),
        // Bare `git branch` lists. Otherwise: only known listing flags, plus
        // bare words in list mode. NOT `-l`, which historically meant
        // create-with-reflog.
        "branch" => args.iter().all(|a| {
            is(a, LISTS)
                || is(a, SHAPES)
                || matches!(
                    a.as_str(),
                    "-a" | "-r" | "-v" | "-vv" | "--all" | "--remotes" | "--show-current"
                )
                || (lists && !a.starts_with('-'))
        }),
        "stash" => matches!(
            args.first().map(String::as_str),
            Some("list") | Some("show")
        ),
        _ => false,
    }
}

/// PowerShell's commands that write files (#538). Codex on Windows sends them
/// under `Bash`, so every shell call is checked for them.
const PS_WRITES: &[&str] = &[
    "Set-Content",
    "Add-Content",
    "Clear-Content",
    "Out-File",
    "Tee-Object",
    "New-Item",
    "Remove-Item",
    "Move-Item",
    "Copy-Item",
    "Rename-Item",
];

/// Their short names, which mean something else in other shells. `rm`, `mv`,
/// `cp` and `tee` are writes there too, so they aren't listed.
const PS_ALIASES: &[(&str, &str)] = &[
    ("sc", "Set-Content"),
    ("ac", "Add-Content"),
    ("clc", "Clear-Content"),
    ("ni", "New-Item"),
    ("ri", "Remove-Item"),
    ("rd", "Remove-Item"),
    ("rmdir", "Remove-Item"),
    ("del", "Remove-Item"),
    ("erase", "Remove-Item"),
    ("mi", "Move-Item"),
    ("move", "Move-Item"),
    ("ci", "Copy-Item"),
    ("cpi", "Copy-Item"),
    ("copy", "Copy-Item"),
    ("rni", "Rename-Item"),
    ("ren", "Rename-Item"),
];

/// Whether a command's name can start at `i`. Stricter than `at_boundary`:
/// `rg Set-Content src` only mentions one.
fn starts_command(c: &[char], i: usize) -> bool {
    let before = c[..i].iter().rev().find(|ch| !matches!(ch, ' ' | '\t'));
    before.map_or(true, |ch| "\r\n;&|({=".contains(*ch))
}

/// Whether the whole word at `i` is `word`, in any case.
fn word_is(c: &[char], i: usize, word: &str) -> bool {
    let end = i + word.len();
    c.len() >= end
        && c[i..end]
            .iter()
            .zip(word.chars())
            .all(|(a, b)| a.eq_ignore_ascii_case(&b))
        && !c
            .get(end)
            .is_some_and(|ch| is_word(*ch) || matches!(ch, '-' | '.' | '/' | '\\' | ':'))
}

/// Whether what follows `Remove-Item` names one environment variable
/// (`Env:NAME`) and no file.
fn removes_env_var(args: &str) -> bool {
    let args = args.split([';', '|', '}', '\n']).next().unwrap_or("");
    let path = args.split_whitespace().find(|w| !w.starts_with('-'));
    let path = path.unwrap_or("").trim_start_matches(['"', '\'']);
    !args.contains(',')
        && path
            .get(..4)
            .is_some_and(|drive| drive.eq_ignore_ascii_case("env:"))
}

/// A PowerShell command spelled so the shell checks can read it: `\` is a plain
/// character there and the backtick escapes, and short names are written out.
fn powershell_as_bash(command: &str) -> String {
    let respell = |ch| match ch {
        '\\' => '/',
        '`' => '\\',
        _ => ch,
    };
    let text: String = command.chars().map(respell).collect();
    // Masking keeps one character for each, so positions match.
    let scan = chars(&mask_quoted_spans(&text).unwrap_or_else(|| text.clone()));
    let mut out = String::with_capacity(text.len());
    let mut skip = 0;
    for (i, ch) in text.chars().enumerate() {
        if skip > 0 {
            skip -= 1;
            continue;
        }
        let respelled = PS_ALIASES
            .iter()
            .chain(&[("Remove-Item", "Remove-Item")])
            .find(|(word, _)| word_is(&scan, i, word) && starts_command(&scan, i));
        if let Some((word, name)) = respelled {
            let args: String = text.chars().skip(i + word.len()).collect();
            let env = *name == "Remove-Item" && removes_env_var(&args);
            out += if env { "unset" } else { name };
            skip = word.len() - 1;
        } else {
            out.push(ch);
        }
    }
    out
}

/// #333: the classifier names its evidence. `None` = not a write; `Some(tok)`
/// = a write, where `tok` is the matched token — surfaced in the deny reason
/// so a misclassification is a one-line diagnosis instead of a guessing game.
fn write_patterns_token(command: &str, skip: SkipPattern) -> Option<String> {
    raw_write_token(command, skip).or_else(|| parsed_write_token(command, skip))
}

/// The write a scan of the raw line finds.
fn raw_write_token(command: &str, skip: SkipPattern) -> Option<String> {
    // Quote-blind checks first, on the RAW command: redirects have their own
    // quote-awareness (#299 case 3), and the python/node inspectors read
    // quoted script bodies on purpose.
    if redirect_is_write(command) {
        return Some("redirect".to_string());
    }
    if python_dash_c_writes(command) {
        return Some("python -c".to_string());
    }
    // #362: node -e joins python -c as body-inspected (raw command — the
    // quoted script is exactly what it reads), replacing the flag-alone
    // classification below that denied pure-expression one-liners.
    if node_dash_e_writes(command) {
        return Some("node -e".to_string());
    }
    if interpreter_heredoc_writes(command) {
        return Some("interpreter heredoc".to_string());
    }
    let masked_owned = mask_quoted_spans(command);
    let scan: &str = masked_owned.as_deref().unwrap_or(command);
    let c = chars(scan);
    if open_write_mode(&c) {
        return Some("open(write-mode)".to_string());
    }
    scan_write_token(scan, skip)
}

/// The write named by the bare words of `scan`, whose quoted text is blanked.
fn scan_write_token(scan: &str, skip: SkipPattern) -> Option<String> {
    let c = chars(scan);
    if cmd_word(&c, &["tee"]) {
        return Some("tee".to_string());
    }
    if cmd_inplace(&c, "sed", "-i") {
        return Some("sed -i".to_string());
    }
    if cmd_inplace(&c, "perl", "-i") {
        return Some("perl -i".to_string());
    }
    for w in ["rm", "mv", "cp", "truncate", "install"] {
        if cmd_word(&c, &[w]) {
            return Some(w.to_string());
        }
    }
    for w in PS_WRITES {
        if (0..c.len()).any(|i| word_is(&c, i, w) && starts_command(&c, i)) {
            return Some(w.to_string());
        }
    }
    for (verb, args) in git_verb_segments(&c) {
        if !git_invocation_is_readonly(verb, &args) {
            return Some(format!("git {}", verb));
        }
    }
    if skip != SkipPattern::GhIssueWrite && gh_issue_write(&c) {
        return Some("gh issue <write-verb>".to_string());
    }
    if cmd_flag(&c, "bash", "-c") {
        return Some("bash -c".to_string());
    }
    if cmd_flag(&c, "sh", "-c") {
        return Some("sh -c".to_string());
    }
    None
}

/// The same question asked of each command as the grammar reads it, for what a
/// scan of the raw line can't see.
fn parsed_write_token(command: &str, skip: SkipPattern) -> Option<String> {
    let line = read_shell(command);
    line.parsed_commands().iter().find_map(|c| {
        let scan = command_scan(&line.text, c);
        if let Some(token) = scan_write_token(&scan, skip) {
            return Some(token);
        }
        // An inline script is read from the raw text, which finds its
        // interpreter only under a plain name.
        if let Some(name) = c.unwrapped().first() {
            let plain = name.bare();
            if plain != line.text[name.range.clone()] {
                let raw = plain + &line.text[name.range.end..c.range.end.max(name.range.end)];
                if python_dash_c_writes(&raw) {
                    return Some("python -c".to_string());
                }
                if node_dash_e_writes(&raw) {
                    return Some("node -e".to_string());
                }
            }
        }
        let writes = |t: &&str| !is_nonrepo_redirect_target(t) && !t.starts_with(">(");
        if redirect_files(c).any(|t| writes(&t)) {
            return Some("redirect".to_string());
        }
        let dd = dd_files(c).any(|t| writes(&t));
        dd.then(|| "dd of=".to_string())
    })
}

/// One command's text for `scan_write_token`. Its name, and the options and
/// subcommand that make it a write, lose their quotes; any other quoted word is
/// blanked, as data. So is a word holding a `$(…)`, whose commands come
/// separately.
fn command_scan(text: &str, command: &ShellCommand) -> String {
    let words = command.unwrapped();
    let name = words.first().map(|w| w.bare()).unwrap_or_default();
    // How many words after its options pick what the command does.
    let mut subcommands: usize = match name.as_str() {
        "git" => 1,
        "gh" => 2,
        _ => 0,
    };
    let options = matches!(name.as_str(), "sed" | "perl" | "bash" | "sh");
    let mut is_value = false;
    let mut out = String::new();
    for (i, word) in words.iter().enumerate() {
        let raw = &text[word.range.clone()];
        let plain = word.bare();
        let is_option = plain.starts_with('-');
        let picks = i == 0
            || (is_option && (options || subcommands > 0))
            || (!is_option && !is_value && subcommands > 0);
        if i > 0 && !is_option && !is_value {
            subcommands = subcommands.saturating_sub(1);
        }
        is_value = name == "git" && GIT_VALUE_OPTIONS.contains(&plain.as_str());
        let one_word = |c: char| !c.is_whitespace() && !";&|`()'\"".contains(c);
        if picks && plain.chars().all(one_word) {
            out += &plain;
        } else if raw.contains(['`', '(']) {
            out += "\"\"";
        } else {
            out += &mask_quoted_spans(raw).unwrap_or_default();
        }
        out.push(' ');
    }
    out
}

/// The files a command's redirects write.
fn redirect_files(command: &ShellCommand) -> impl Iterator<Item = &str> {
    let writes = command.redirects.iter().filter(|r| r.writes_file());
    writes.map(|r| r.target.text.as_str())
}

/// The files `dd` writes.
fn dd_files(command: &ShellCommand) -> impl Iterator<Item = &str> {
    let words = command.unwrapped();
    let dd = words.first().is_some_and(|w| w.bare() == "dd");
    let args = words.iter().filter(move |_| dd);
    args.filter_map(|w| w.text.strip_prefix("of="))
}

/// The files a command writes by redirect, `tee` or `dd`.
fn command_files(command: &ShellCommand) -> impl Iterator<Item = &str> {
    let words = command.unwrapped();
    let tee = words.first().is_some_and(|w| w.bare() == "tee");
    let args = words.iter().skip(1).filter(move |_| tee);
    let files = args
        .map(|w| w.text.as_str())
        .filter(|w| !w.starts_with('-'));
    redirect_files(command)
        .chain(files)
        .chain(dd_files(command))
}

fn write_patterns_match(command: &str, skip: SkipPattern) -> bool {
    write_patterns_token(command, skip).is_some()
}

fn bash_writes(command: &str) -> bool {
    write_patterns_match(command, SkipPattern::None)
}

/// conventions.md, "Issue-only forge work with no repo diff".
fn forge_issue_only_write(command: &str) -> bool {
    let c = chars(command);
    if !cmd_verb(&c, &["gh"], Some(&["issue"]), FORGE_ISSUE_ONLY_VERBS) {
        return false;
    }
    // Any redirect at all disqualifies, regardless of target — the refusal
    // that forces "write the body file in its own step".
    if has_redirect(command) {
        return false;
    }
    !write_patterns_match(command, SkipPattern::GhIssueWrite)
}

/// Issue #176: `gh … --body @…`. `(?:^|\s|;|&&|\|\||\|)gh\s.*?--body\s+@\S`,
/// MULTILINE — ported per line because `.` never crosses a newline.
///
/// The deny prints `Detected: <span>`, so it needs the matched span, not just
/// the boolean. The span opens at the
/// boundary token the alternation consumed — `^` (zero-width), one whitespace
/// / `;` / `|` character, or the two-character `&&` / `||` — and closes one
/// character past the `@`. Trimming then removes a whitespace opener but
/// leaves `;` / `|` / `&&` in place.
fn gh_body_at_match(command: &str) -> Option<String> {
    for line in command.split('\n') {
        let c = chars(line);
        for i in 0..c.len() {
            let boundary = i == 0
                || matches!(c[i - 1], ' ' | '\t' | '\r' | '\u{b}' | '\u{c}' | ';' | '|')
                || (c[i - 1] == '&' && i >= 2 && c[i - 2] == '&');
            if !boundary {
                continue;
            }
            let Some(j) = lit(&c, i, "gh") else { continue };
            if j >= c.len() || !c[j].is_whitespace() {
                continue;
            }
            // Where this `gh` command ends on the line.
            let mut end = j;
            loop {
                let word = ws0(&c, end);
                end = shell_word_end(&c, word);
                if end == word {
                    break;
                }
            }
            for k in j..end {
                let Some(m) = lit(&c, k, "--body") else {
                    continue;
                };
                let Some(m) = ws1(&c, m) else { continue };
                if m < c.len() && c[m] == '@' && m + 1 < c.len() && !c[m + 1].is_whitespace() {
                    // Leftmost start: the two-character alternatives (`&&`,
                    // `||`) begin one position earlier than the single-char
                    // ones, and re.search takes the earliest start that
                    // matches at all.
                    let start = if i == 0 {
                        0
                    } else if i >= 2 && c[i - 1] == c[i - 2] && matches!(c[i - 1], '&' | '|') {
                        i - 2
                    } else {
                        i - 1
                    };
                    let matched: String = c[start..m + 2].iter().collect();
                    return Some(matched.trim().to_string());
                }
            }
        }
    }
    None
}

// --- cross-boundary signature + SHA verification ----------------------------

// #363: blank heredoc BODIES before the publishing screens (signature,
// session-url, sha) look for forge-write shapes. Heredoc content is text
// being written into a file, not command text — Walt's case wrote a draft
// whose prose mentioned `gh issue create … --body-file <file>`, and the
// signature scan matched it, then denied on the not-yet-existing body file
// (#331's unreadable-body rule, correctly load-bearing, aimed at a
// misparse). Line-based: introducers (`<<TAG`, `<<-TAG`, quoted tags) queue
// in order, body lines blank until the terminator line, the terminator and
// all command lines survive. A heredoc that never terminates returns the
// command UNCHANGED — ambiguity degrades to today's over-denying, never to
// under-screening. The Bash write classifier's view is deliberately
// untouched: a heredoc that writes a file still classifies as that write.
pub(crate) fn mask_heredoc_bodies(command: &str) -> String {
    if !command.contains("<<") {
        return command.to_string();
    }
    fn introducers(line: &str) -> Vec<(String, bool)> {
        let c: Vec<char> = line.chars().collect();
        let mut out = Vec::new();
        let mut i = 0;
        while i + 1 < c.len() {
            if c[i] == '<' && c[i + 1] == '<' {
                // Not a here-string (<<<) and not the tail of one.
                if (i + 2 < c.len() && c[i + 2] == '<') || (i > 0 && c[i - 1] == '<') {
                    i += 1;
                    continue;
                }
                let mut j = i + 2;
                let dash = j < c.len() && c[j] == '-';
                if dash {
                    j += 1;
                }
                while j < c.len() && c[j] == ' ' {
                    j += 1;
                }
                let quote = if j < c.len() && (c[j] == '\'' || c[j] == '"') {
                    let q = c[j];
                    j += 1;
                    Some(q)
                } else {
                    None
                };
                let start = j;
                while j < c.len() && (c[j].is_ascii_alphanumeric() || c[j] == '_') {
                    j += 1;
                }
                if j > start {
                    if let Some(q) = quote {
                        if j < c.len() && c[j] == q {
                            j += 1;
                        } else {
                            i += 1;
                            continue; // unterminated quoted tag: not an introducer
                        }
                    }
                    out.push((
                        c[start..]
                            .iter()
                            .take(j - start - quote.map_or(0, |_| 1))
                            .collect::<String>(),
                        dash,
                    ));
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
        out
    }
    let mut masked_lines: Vec<String> = Vec::new();
    let mut queue: std::collections::VecDeque<(String, bool)> = std::collections::VecDeque::new();
    for line in command.lines() {
        if let Some((tag, dash)) = queue.front().cloned() {
            let candidate = if dash {
                line.trim_start_matches('\t')
            } else {
                line
            };
            if candidate == tag {
                queue.pop_front();
                masked_lines.push(line.to_string());
            } else {
                masked_lines.push(" ".repeat(line.chars().count()));
            }
            continue;
        }
        for intro in introducers(line) {
            queue.push_back(intro);
        }
        masked_lines.push(line.to_string());
    }
    if !queue.is_empty() {
        // Unterminated heredoc: can't tell body from command — fall back.
        return command.to_string();
    }
    masked_lines.join("\n")
}

// --- Bash write-target extraction (issue-387) --------------------------------
//
// `bash_writes` already answers "is this command a
// write"; the functions below answer "to what path", for the tractable
// subset named in the item: `>`, `>>`, `tee`, and heredoc redirects (the
// heredoc's own `>` target, not its body). They exist because neither Bash
// branch calls `trace_would_deny_unaddressed` today -- the guard denies
// uncovered Bash writes correctly (enforcement is not the gap), but it can
// only ask "does ANY item cover the worklist", never "does an item cover
// THIS path", so #368's question is unanswerable for the majority of writes
// in this repo (197 Bash vs. 33 Write + 11 Edit, tool calls since
// 2026-09-13).
//
// Same invariant `mask_heredoc_bodies` above documents for its neighbouring
// parser, carried over verbatim: ambiguity degrades to declining, never to a
// guessed path. A wrong path is a confidently false observation; "could not
// determine" is not. Command substitution, variable expansion, and `eval`
// make the general case undecidable, so this does not attempt it -- it
// extracts the tractable shapes and says "unknown" about everything else.

/// A target token that embeds shell expansion cannot be trusted as the
/// literal path the shell will actually write -- `$VAR` or `` `cmd` `` might
/// resolve to any path at all, including one outside the extracted token's
/// apparent shape. Reporting it as-is would be exactly the "guessed path"
/// the invariant above forbids.
fn bash_target_is_untrustworthy(token: &str) -> bool {
    // `> >(cmd)` names a process, not a file.
    token.contains(['$', '`']) || token.starts_with(">(")
}

/// The outcome of trying to extract Bash write targets from a command that
/// already classifies as a write. `Unknown` is not an error -- it is the
/// honest answer for every shape outside the tractable subset (`sed -i`,
/// `rm`/`mv`/`cp`, `git`, `python -c`, ...) and for any tractable shape whose
/// target could not be trusted (expansion-bearing).
enum BashWriteTarget {
    /// One or more concrete, literal write targets, as written in the
    /// command -- not yet resolved against a project root.
    Paths(Vec<String>),
    /// The command is a write; no target could be safely determined.
    Unknown,
}

fn bash_write_targets(command: &str) -> BashWriteTarget {
    let line = read_shell(command);
    if line.unread.is_some() {
        return BashWriteTarget::Unknown;
    }
    let mut out: Vec<String> = Vec::new();
    for target in line.commands.iter().flat_map(command_files) {
        if bash_target_is_untrustworthy(target) {
            return BashWriteTarget::Unknown;
        }
        if !target.is_empty() && !out.iter().any(|seen| seen == target) {
            out.push(target.to_string());
        }
    }
    if out.is_empty() {
        return BashWriteTarget::Unknown;
    }
    BashWriteTarget::Paths(out)
}

const FORGE_WRITE_VERBS: &[&str] = &["create", "comment", "note", "edit", "update", "review"];

fn is_forge_write(command: &str) -> bool {
    let c = chars(command);
    if cmd_verb(
        &c,
        &["gh", "glab"],
        Some(&["issue", "pr", "mr"]),
        FORGE_WRITE_VERBS,
    ) {
        return true;
    }
    if cmd_verb(&c, &["gh"], Some(&["gist"]), &["create", "edit"])
        || cmd_verb(&c, &["glab"], Some(&["snippet"]), &["create", "update"])
    {
        return true;
    }
    let lower = command.to_ascii_lowercase();
    let explicit = lower.contains("gh api")
        && (lower.contains("--method post")
            || lower.contains("--method patch")
            || lower.contains("-x post")
            || lower.contains("-x patch"))
        && (lower.contains("/comments") || lower.contains("gists/"));
    explicit
        || gh_api_calls(&c)
            .iter()
            .any(|words| gh_api_call_posts(words))
}

/// Where each shell word outside quotes begins. Text whose quotes don't
/// balance can't be read that way, so there every boundary counts.
fn word_starts(c: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < c.len() {
        if quote.is_none() && at_boundary(c, i) {
            out.push(i);
        }
        if c[i] == '\\' && quote != Some('\'') {
            i += 2;
            continue;
        }
        match quote {
            Some(q) if c[i] == q => quote = None,
            None if matches!(c[i], '\'' | '"') => quote = Some(c[i]),
            _ => {}
        }
        i += 1;
    }
    if quote.is_some() {
        return (0..c.len()).filter(|&i| at_boundary(c, i)).collect();
    }
    out
}

/// The words after `gh api` in each such call, as written.
fn gh_api_calls(c: &[char]) -> Vec<Vec<String>> {
    let call_at = |i: usize| {
        let j = lit(c, ws1(c, lit(c, i, "gh")?)?, "api")?;
        word_end(c, j).then_some(j)
    };
    let mut out = Vec::new();
    for mut p in word_starts(c).into_iter().filter_map(call_at) {
        let mut words = Vec::new();
        loop {
            while p < c.len() && matches!(c[p], ' ' | '\t') {
                p += 1;
            }
            if let Some(next) = lit(c, p, "\\\n") {
                p = next;
                continue;
            }
            let end = shell_word_end(c, p);
            if end == p {
                break;
            }
            words.push(c[p..end].iter().collect());
            p = end;
        }
        out.push(words);
    }
    out
}

/// A `gh api` flag's values, whichever way they are joined to it: `-X POST`,
/// `-XPOST`, `--method=POST`.
fn gh_api_flag<'a>(words: &'a [String], short: &str, long: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < words.len() {
        let word = words[i].as_str();
        if word == short || word == long {
            i += 1;
            out.extend(words.get(i).map(String::as_str));
        } else if let Some(rest) = word.strip_prefix(long) {
            out.extend(rest.strip_prefix('='));
        } else if let Some(rest) = word.strip_prefix(short) {
            out.push(rest.strip_prefix('=').unwrap_or(rest));
        }
        i += 1;
    }
    out
}

/// Whether this call writes a comment or a gist. With no method given, `gh api`
/// sends POST as soon as it has a field or an input file.
fn gh_api_call_posts(words: &[String]) -> bool {
    let method = gh_api_flag(words, "-X", "--method").last().copied();
    let posts = match method {
        Some(m) => {
            let m = strip_surrounding_quotes(m);
            m.eq_ignore_ascii_case("post") || m.eq_ignore_ascii_case("patch")
        }
        None => {
            !gh_api_flag(words, "-f", "--raw-field").is_empty()
                || !gh_api_flag(words, "-F", "--field").is_empty()
                || words
                    .iter()
                    .any(|w| w == "--input" || w.starts_with("--input="))
        }
    };
    posts
        && words
            .iter()
            .any(|w| w.contains("/comments") || w.contains("gists/"))
}

fn forge_positional_body_file(command: &str) -> Option<String> {
    let lower = command.to_ascii_lowercase();
    let file_backed = lower.contains("gh gist edit")
        || lower.contains("gh gist create")
        || lower.contains("glab snippet create")
        || lower.contains("glab snippet update");
    if !file_backed {
        return None;
    }
    let word = first_word(command.split_whitespace().last()?);
    let token = word.trim_matches(['\'', '"']);
    (!token.is_empty() && !token.starts_with('-')).then(|| normalize_body_file_path(token))
}

fn forge_api_body(command: &str) -> Option<String> {
    // A field's quotes may open before `body=` or after it.
    for words in gh_api_calls(&chars(command)) {
        let fields = gh_api_flag(&words, "-f", "--raw-field")
            .into_iter()
            .chain(gh_api_flag(&words, "-F", "--field"));
        for field in fields {
            if let Some(value) = field.strip_prefix("body=") {
                return Some(unquote_shell(value));
            }
            if let Some(value) = unquote_shell(field).strip_prefix("body=") {
                return Some(value.to_string());
            }
        }
    }
    let lower = command.to_ascii_lowercase();
    let body_pos = lower.find("body=")?;
    let start = body_pos + "body=".len();
    let bytes = command.as_bytes();
    let quote = body_pos
        .checked_sub(1)
        .and_then(|i| bytes.get(i).copied())
        .filter(|b| matches!(*b, b'\'' | b'"'));
    let mut end = start;
    while end < bytes.len() {
        if quote
            .map(|q| bytes[end] == q)
            .unwrap_or(bytes[end].is_ascii_whitespace())
        {
            break;
        }
        end += 1;
    }
    Some(command[start..end].replace("\\n", "\n"))
}

/// `(?:--body-file|-F)(?:=|\s+)(value)`, with two #347 corrections to the
/// original naive positional scan:
/// - Flags are matched only OUTSIDE quoted regions and at a token boundary —
///   a `-F` inside a quoted `--title` argument is prose, not a flag (filing
///   #347 itself was denied on exactly that).
/// - `-F` in gh api carries field syntax: `-F key=@path` is file-backed and
///   the file is the part after the `@` (the prefix was previously left on
///   the path, so a readable signed body was denied as unreadable);
///   `-F key=value` with no `@` names no file and the scan continues.
// guard-no-session-urls: session URLs are private telemetry; a commit or
// forge body carrying one publishes it irreversibly, and no opt-in exists.
// The prose rule (conventions, 'No session URLs in public artifacts')
// demonstrably does not bind a session whose harness default says to append
// the trailer — every ~/budget commit on 2026-09-06 carried one despite the
// seeded rule — so this is enforcement, the cargo-fmt-at-the-gate shape.
// The matcher is deliberately narrow: the session-URL host path and the
// trailer key, case-insensitive. Both are Claude's: the only agent seen adding
// one to a commit. OpenCode 2.4.3 can share a session, but its server makes the
// address and none has been captured; codex-cli 0.180.0's binary holds no
// session address. Add a form here when there is a real one to match. It is
// applied only to publishing-shaped
// commands (git commit, forge writes) so a grep or trace inspection that
// mentions the URL stays an ordinary read.
pub(crate) fn contains_session_url(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("claude.ai/code/") || lower.contains("claude-session:")
}

// A command that runs `git … commit` in any of its segments. Segment-scoped
// so `git log | grep commit` doesn't read as a commit — and even a false
// positive only matters when the same command also carries a session URL.
fn is_git_commit_command(command: &str) -> bool {
    for line in command.split(['\n', ';', '|']) {
        for sub in line.split("&&") {
            let toks: Vec<&str> = sub.split_whitespace().collect();
            if let Some(gi) = toks.iter().position(|t| *t == "git") {
                if toks[gi + 1..].iter().any(|t| *t == "commit") {
                    return true;
                }
            }
        }
    }
    false
}

// `git commit -F <path>` / `--file <path>` — the message file the guard must
// scan, since the violation rides the message, not the command line.
fn git_commit_message_file_arg(command: &str) -> Option<String> {
    let toks: Vec<&str> = command.split_whitespace().collect();
    for (i, t) in toks.iter().enumerate() {
        if (*t == "-F" || *t == "--file") && i + 1 < toks.len() {
            let word = first_word(toks[i + 1]);
            let v = word.trim_matches(|ch: char| ch == '"' || ch == '\'');
            if !v.is_empty() {
                return Some(v.to_string());
            }
        }
        if let Some(v) = t.strip_prefix("--file=") {
            return Some(
                first_word(v)
                    .trim_matches(|ch: char| ch == '"' || ch == '\'')
                    .to_string(),
            );
        }
    }
    None
}

// deny when a publishing-shaped command carries a session URL in its command
// text (heredoc bodies included: a commit message is often one) or in a
// readable message/body file. Returns ("deny", where) or
// ("skip", ""). An unreadable named file is left to the signature check's
// existing unreadable-body denial — this check never fails open on text it
// DID read.
fn session_url_verdict(command: &str, cwd: &Path) -> (&'static str, String) {
    let raw = command;
    let masked = mask_heredoc_bodies(command); // #363
    let command = masked.as_str();
    if !is_git_commit_command(command) && !is_forge_write(command) {
        return ("skip", String::new());
    }
    if contains_session_url(raw) {
        return ("deny", "command-text".to_string());
    }
    let mut paths: Vec<String> = Vec::new();
    if let Some(p) = git_commit_message_file_arg(command) {
        paths.push(p);
    }
    for part in forge_commands(command).unwrap_or_default() {
        paths.extend(body_file_arg(&part));
        paths.extend(input_file_arg(&part));
    }
    for p in paths {
        if p == "-" {
            continue;
        }
        let candidate = Path::new(&p);
        let text = std::fs::read_to_string(candidate)
            .or_else(|_| std::fs::read_to_string(cwd.join(candidate)));
        if let Ok(text) = text {
            if contains_session_url(&text) {
                return ("deny", p);
            }
        }
    }
    ("skip", String::new())
}

fn body_file_arg(command: &str) -> Option<String> {
    let c = chars(command);
    let mut quote: Option<char> = None;
    let mut i = 0usize;
    while i < c.len() {
        if let Some(q) = quote {
            if c[i] == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if matches!(c[i], '\'' | '"') {
            quote = Some(c[i]);
            i += 1;
            continue;
        }
        let mut matched_end: Option<usize> = None;
        for flag in ["--body-file", "-F"] {
            if !at_boundary(&c, i) {
                break;
            }
            let Some(j) = lit(&c, i, flag) else { continue };
            let k = if j < c.len() && c[j] == '=' {
                j + 1
            } else if let Some(k) = ws1(&c, j) {
                k
            } else {
                continue;
            };
            // The value is one shell word: quoted paths may contain spaces
            // and separators.
            let e = shell_word_end(&c, k);
            if e > k {
                let raw: String = c[k..e].iter().collect();
                if flag == "-F" {
                    if let Some((_, value)) = raw.split_once('=') {
                        let value = strip_surrounding_quotes(value);
                        match value.strip_prefix('@') {
                            Some(path) => return Some(normalize_body_file_path(path)),
                            // Inline field, not a file: skip the value and
                            // keep scanning (a real --body-file may follow).
                            None => {
                                matched_end = Some(e);
                                break;
                            }
                        }
                    }
                }
                return Some(normalize_body_file_path(&raw));
            }
        }
        i = matched_end.unwrap_or(i + 1);
    }
    None
}

/// `--input(?:=|\s+)(\S+)` — gh api's JSON payload file. Recognized (#347) so
/// the file-backed `--input` route is signature-verified like `-F body=@`,
/// instead of falling open as no-inspectable-body while the equivalent
/// field-syntax write is checked.
fn input_file_arg(command: &str) -> Option<String> {
    if !command.to_ascii_lowercase().contains("gh api") {
        return None;
    }
    let c = chars(command);
    for i in word_starts(&c) {
        let Some(j) = lit(&c, i, "--input") else {
            continue;
        };
        let k = if j < c.len() && c[j] == '=' {
            j + 1
        } else if let Some(k) = ws1(&c, j) {
            k
        } else {
            continue;
        };
        let e = shell_word_end(&c, k);
        if e > k {
            let raw: String = c[k..e].iter().collect();
            return Some(normalize_body_file_path(&raw));
        }
    }
    None
}

/// `(?:--body|-b|--message|-m|--description)(?:=|\s+)("…"|'…'|\S+)`, for a
/// flag that is a word of its own: one inside a quoted title is prose (#347).
fn body_literal_arg(command: &str) -> Option<String> {
    let c = chars(command);
    for i in word_starts(&c) {
        for flag in ["--body", "-b", "--message", "-m", "--description"] {
            let Some(j) = lit(&c, i, flag) else { continue };
            let k = if j < c.len() && c[j] == '=' {
                j + 1
            } else if let Some(k) = ws1(&c, j) {
                k
            } else {
                continue;
            };
            if k >= c.len() {
                continue;
            }
            if c[k] == '"' {
                let mut e = k + 1;
                while e < c.len() {
                    if c[e] == '\\' && e + 1 < c.len() {
                        e += 2;
                        continue;
                    }
                    if c[e] == '"' {
                        return Some(c[k..=e].iter().collect());
                    }
                    e += 1;
                }
                // Unterminated: fall through to the \S+ arm, as the regex would.
            } else if c[k] == '\'' {
                let mut e = k + 1;
                while e < c.len() && c[e] != '\'' {
                    e += 1;
                }
                if e < c.len() {
                    return Some(c[k..=e].iter().collect());
                }
            }
            let mut e = k;
            while e < c.len() && !c[e].is_whitespace() {
                e += 1;
            }
            if e > k {
                return Some(c[k..e].iter().collect());
            }
        }
    }
    None
}

/// #331: strip exactly one pair of matching surrounding quotes, nothing else.
/// Deliberately NOT unquote_shell: its `\n` unescaping would corrupt a Windows
/// path like `C:\Users\jon\new\body.md`, turning `\new` into a newline. A
/// path token needs its bytes preserved.
fn strip_surrounding_quotes(value: &str) -> &str {
    let b = value.as_bytes();
    if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

/// #331: an MSYS absolute path (`/c/Users/...`) mapped to its drive form
/// (`C:/Users/...`). Pure and platform-independent so it can be tested
/// anywhere; call sites gate on Windows, where the Bash tool is a Git Bash
/// shell and the MSYS spelling is the natural one. On POSIX `/c/...` is a
/// legitimate real path and must not be rewritten.
pub(crate) fn msys_drive_path(value: &str) -> Option<String> {
    let c: Vec<char> = value.chars().collect();
    if c.len() >= 2 && c[0] == '/' && c[1].is_ascii_alphabetic() && (c.len() == 2 || c[2] == '/') {
        let rest: String = c[2..].iter().collect();
        return Some(format!("{}:{}", c[1].to_ascii_uppercase(), rest));
    }
    None
}

/// #331: what body_file_arg and the positional variant hand onward. Quoted
/// paths are the idiomatic Windows spelling and were previously taken
/// verbatim — the file then never opened, and the guard blamed the signature.
fn normalize_body_file_path(raw: &str) -> String {
    let stripped = strip_surrounding_quotes(raw);
    if cfg!(windows) {
        if let Some(mapped) = msys_drive_path(stripped) {
            return mapped;
        }
    }
    stripped.to_string()
}

fn unquote_shell(value: &str) -> String {
    let v: Vec<char> = value.chars().collect();
    if v.len() >= 2 && v[0] == v[v.len() - 1] && matches!(v[0], '\'' | '"') {
        let inner: String = v[1..v.len() - 1].iter().collect();
        return inner.replace("\\\"", "\"").replace("\\n", "\n");
    }
    value.to_string()
}

/// (body_text, reason). None body means "unreadable", with reason naming why.
fn crossboundary_body(command: &str, cwd: &Path) -> (Option<String>, &'static str) {
    if let Some(path) = body_file_arg(command) {
        if path == "-" {
            return (None, "body-file-stdin");
        }
        return match std::fs::read(cwd.join(&path)) {
            Ok(bytes) => (
                Some(String::from_utf8_lossy(&bytes).into_owned()),
                "body-file",
            ),
            Err(_) => (None, "body-file-unreadable"),
        };
    }
    // #347: gh api --input <file> is a JSON payload; its `body` field is the
    // inspectable prose. A payload with no body field is metadata-only
    // (input-json-no-body fails open at the verdict sites); an unreadable or
    // unparseable named file is denied, per #331's named-file principle.
    if let Some(path) = input_file_arg(command) {
        if path == "-" {
            return (None, "input-file-stdin");
        }
        return match std::fs::read(cwd.join(&path)) {
            Ok(bytes) => match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(v) => match v.get("body").and_then(|b| b.as_str()) {
                    Some(b) => (Some(b.to_string()), "input-json-body"),
                    None => (None, "input-json-no-body"),
                },
                Err(_) => (None, "input-json-unparseable"),
            },
            Err(_) => (None, "input-file-unreadable"),
        };
    }
    if let Some(lit) = body_literal_arg(command) {
        return (Some(unquote_shell(&lit)), "body-literal");
    }
    if let Some(body) = forge_api_body(command) {
        return (Some(body), "api-body-field");
    }
    if let Some(path) = forge_positional_body_file(command) {
        return match std::fs::read(cwd.join(&path)) {
            Ok(bytes) => (
                Some(String::from_utf8_lossy(&bytes).into_owned()),
                "positional-body-file",
            ),
            Err(_) => (None, "positional-body-file-unreadable"),
        };
    }
    (None, "no-body-flag")
}

fn normalize_repo_locator(remote: &str) -> Option<String> {
    let mut value = remote.trim().trim_end_matches('/').to_string();
    if let Some(rest) = value.strip_prefix("git@") {
        let (host, path) = rest.split_once(':')?;
        value = format!("{host}/{path}");
    } else if let Some((_, rest)) = value.split_once("://") {
        value = rest.to_string();
        if let Some((_, tail)) = value.split_once('@') {
            value = tail.to_string();
        }
    } else {
        return None;
    }
    value = value
        .trim_end_matches('/')
        .trim_end_matches(".git")
        .to_string();
    let (host, path) = value.split_once('/')?;
    if host.is_empty() || path.is_empty() || !host.contains('.') {
        return None;
    }
    Some(format!("{}/{}", host.to_ascii_lowercase(), path))
}

pub(crate) fn expected_repo_locator(cwd: &Path) -> Option<String> {
    let safe_directory = format!("safe.directory={}", cwd.display());
    let output = crate::hidden_command("git")
        .args(["-c", &safe_directory, "remote", "get-url", "origin"])
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    normalize_repo_locator(&String::from_utf8_lossy(&output.stdout))
}

// awaiting-cross-machine-agent-moves: the parsed agent signature, shared
// with the Awaiting You sweep in lib.rs — one grammar, two consumers. The
// standing slots after thread and model are optional and positional:
// `<os>` (added 2026-09-05, #346 legibility) then `<machine>` (the short
// hostname, added same day so two same-OS machines are distinguishable and
// the sweep can classify same-account comments exactly). Older two- and
// three-slot signatures parse with the trailing fields None.
//
// An optional `version` slot (added 2026-09-07) leads the parenthetical when
// present: a first slot of the literal form "Bram <version>" (a non-empty
// remainder after the "Bram " prefix) is captured as `version` and the
// standing slots shift over by one — thread becomes the second slot rather
// than the first. A first slot that merely starts with letters spelling
// "Bram" without the trailing space plus content (e.g. "Bramble 5") is not a
// version: it falls through to ordinary thread validation and fails it.
// Signatures with no version slot at all parse exactly as before, with
// `version: None`.
pub(crate) struct AgentSignature<'a> {
    // The thread slot ("main thread" | "subagent") is validated by the parser
    // but not stored: no consumer reads it yet. Re-add the field when one does.
    // The version slot ("Bram 0.6.5"); `signature_version_verdict` compares it
    // against the running instance's version.
    pub(crate) version: Option<&'a str>,
    pub(crate) model: &'a str,
    pub(crate) os: Option<&'a str>,
    pub(crate) machine: Option<&'a str>,
    // awaiting-cross-project-agent-moves: the human-familiar project name
    // ("Bram", "Budget") — display material for the Awaiting surface; the
    // locator is what identity comparisons use.
    pub(crate) project: &'a str,
    pub(crate) locator: &'a str,
    // "<owner>'s <Agent>", the speaker label the Awaiting You sweep shows.
    pub(crate) speaker: &'a str,
    // Expander-only optional bullets (the one-line form carries none).
    // `commit` is the HEAD short sha with any `+dirty` suffix stripped.
    pub(crate) commit: Option<&'a str>,
    pub(crate) item: Option<&'a str>,
    pub(crate) agent_cli: Option<&'a str>,
}

pub(crate) fn parse_agent_signature(line: &str) -> Option<AgentSignature<'_>> {
    let line = line
        .trim()
        .trim_start_matches(|ch| matches!(ch, '_' | '*' | '>' | '#' | '-' | ' '))
        .trim_end_matches(|ch| matches!(ch, '_' | '*' | ' '));
    let (owner, rest) = line.split_once("'s ")?;
    if owner.trim().is_empty() {
        return None;
    }
    let (agent, rest) = rest.split_once(" (")?;
    let speaker = line[..owner.len() + 3 + agent.len()].trim();
    if !matches!(agent, "Claude" | "Codex" | "OpenCode" | "Antigravity") {
        return None;
    }
    let (standing, rest) = rest.split_once(") speaking from the ")?;
    let mut slots = standing.split(", ");
    let first = slots.next()?.trim();
    let (version, thread) = match first.strip_prefix("Bram ") {
        Some(v) if !v.trim().is_empty() => (Some(v.trim()), slots.next()?.trim()),
        _ => (None, first),
    };
    let model = slots.next()?.trim();
    if !matches!(thread, "main thread" | "subagent") || model.is_empty() {
        return None;
    }
    let os = slots.next().map(str::trim).filter(|s| !s.is_empty());
    let machine = slots.next().map(str::trim).filter(|s| !s.is_empty());
    let rest = rest.strip_suffix("):")?;
    let (project, locator) = rest.rsplit_once(" project (")?;
    if project.trim().is_empty() || locator.trim().is_empty() {
        return None;
    }
    Some(AgentSignature {
        version,
        model,
        os,
        machine,
        project: project.trim(),
        locator: locator.trim(),
        speaker,
        commit: None,
        item: None,
        agent_cli: None,
    })
}

/// forge-signature-as-expander: the summary of the expander form,
/// `<owner>'s <Agent> speaking from <locator>`. The fields come from the
/// block's bullets (`parse_expander_signature`).
fn parse_agent_summary(summary: &str) -> Option<AgentSignature<'_>> {
    let summary = summary.trim();
    if summary.contains('\n') {
        return None;
    }
    let (owner, rest) = summary.split_once("'s ")?;
    if owner.trim().is_empty() {
        return None;
    }
    let (agent, locator) = rest.split_once(" speaking from ")?;
    if !matches!(agent, "Claude" | "Codex" | "OpenCode" | "Antigravity") {
        return None;
    }
    let locator = locator.trim();
    if locator.is_empty() {
        return None;
    }
    let project = locator
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(locator);
    Some(AgentSignature {
        version: None,
        model: "",
        os: None,
        machine: None,
        project,
        locator,
        speaker: &summary[..owner.len() + 3 + agent.len()],
        commit: None,
        item: None,
        agent_cli: None,
    })
}

/// The expander form starting at `body[at..]` (which begins with `<details`):
/// summary grammar plus the labeled bullets. Returns the signature and the
/// end offset (in `body`) of the closing `</details>`.
fn parse_expander_signature(body: &str, at: usize) -> Option<(AgentSignature<'_>, usize)> {
    let after = &body[at..];
    let sum_open = after.find("<summary>")? + "<summary>".len();
    let sum_close = sum_open + after[sum_open..].find("</summary>")?;
    let mut sig = parse_agent_summary(&after[sum_open..sum_close])?;
    let details_close = sum_close + after[sum_close..].find("</details>")?;
    for raw in after[sum_close + "</summary>".len()..details_close].lines() {
        let line = raw
            .trim()
            .trim_start_matches(|ch| matches!(ch, '-' | '*' | ' '));
        let Some((label, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match label.trim().to_ascii_lowercase().as_str() {
            "bram" => {
                let v = value
                    .strip_prefix(['v', 'V'])
                    .filter(|r| r.starts_with(|c: char| c.is_ascii_digit()))
                    .unwrap_or(value);
                sig.version = Some(v);
            }
            "model" => sig.model = value,
            "os" => sig.os = Some(value),
            "machine" => sig.machine = Some(value),
            "commit" => {
                let c = value.strip_suffix("+dirty").unwrap_or(value).trim();
                sig.commit = Some(c).filter(|c| !c.is_empty());
            }
            "item" => sig.item = Some(value),
            "agent cli" => sig.agent_cli = Some(value),
            _ => {}
        }
    }
    if sig.model.is_empty() {
        return None;
    }
    Some((sig, at + details_close + "</details>".len()))
}

/// issue-484-details-summary-prs: the most text a details-summary body may
/// carry above its fold. Willison's opener is a sentence or two of the
/// human's own judgement; the cap keeps a whole agent-written description
/// from sitting unsigned above it.
const DETAILS_SUMMARY_OPENER_MAX: usize = 600;

/// forge-body-fold-enforced: a forge body longer than either limit, measured
/// after its signature line, must carry at least one `<details>` fold with a
/// `<summary>`. The rule (environment.md §Forge posts in details-summary
/// form) was missed on 2026-11-09 when it lived only in prose: the Windows
/// reply on #488 went up as ~70 expanded lines and was refolded by hand.
const FORGE_BODY_UNFOLDED_MAX_LINES: usize = 30;
const FORGE_BODY_UNFOLDED_MAX_CHARS: usize = 2_500;

/// The signature of `body` and its byte span. Forms, in order:
///
/// 1. The one-line form as the first non-empty line (span: that line).
/// 2. The expander form (forge-signature-as-expander): the first `<details>`
///    whose `<summary>` is `<owner>'s <Agent> speaking from <locator>`, first
///    in the body or under an opener of at most `DETAILS_SUMMARY_OPENER_MAX`
///    characters (span: the whole `<details>...</details>` block).
/// 3. The details-summary form (issue-484): the one-line form as the
///    `<summary>` of the first `<details>` block, same opener cap (span: the
///    summary text, so the block still counts as the post's fold).
///
/// None when no shape holds. Every consumer reads the signature here, so
/// there is one grammar.
pub(crate) fn parse_body_signature(
    body: &str,
) -> Option<(AgentSignature<'_>, std::ops::Range<usize>)> {
    let first = body.split('\n').find(|l| !l.trim().is_empty())?;
    if let Some(sig) = parse_agent_signature(first) {
        // `first` is a subslice of `body`, so its offset is exact.
        let start = first.as_ptr() as usize - body.as_ptr() as usize;
        return Some((sig, start..start + first.len()));
    }
    let mut from = 0usize;
    let mut nth = 0usize;
    while let Some(rel) = body[from..].find("<details") {
        let at = from + rel;
        if body[..at].trim().chars().count() > DETAILS_SUMMARY_OPENER_MAX {
            return None;
        }
        if let Some((sig, end)) = parse_expander_signature(body, at) {
            return Some((sig, at..end));
        }
        if nth == 0 {
            let after = &body[at..];
            let open = after.find("<summary>")? + "<summary>".len();
            let close = after[open..].find("</summary>")?;
            let raw = &after[open..open + close];
            let summary = raw.trim();
            if !summary.contains('\n') {
                if let Some(sig) = parse_agent_signature(summary) {
                    let start = at + open + (raw.len() - raw.trim_start().len());
                    return Some((sig, start..start + summary.len()));
                }
            }
        }
        nth += 1;
        from = at + "<details".len();
    }
    None
}

/// True iff the body is signed (see `parse_body_signature`) and the signature
/// names this checkout's normalized origin when one is discoverable.
fn body_is_signed(body: &str, cwd: &Path) -> bool {
    let expected = expected_repo_locator(cwd);
    let Some((sig, _)) = parse_body_signature(body) else {
        return false;
    };
    expected
        .as_deref()
        .map(|want| sig.locator.eq_ignore_ascii_case(want))
        .unwrap_or(true)
}

/// The `crossboundary-unsigned` deny text, shared by the Claude and Codex
/// deny sites so they cannot drift (issue-365). The abstract template alone
/// left a field agent guessing at its own repo's locator (`~/budget`, five
/// blind retries) even though `body_is_signed` had already computed the
/// exact expectation and discarded it — this appends that expectation (or,
/// for a genuinely remoteless checkout, states that any host/path-shaped
/// locator is accepted) so the deny teaches instead of only refusing.
fn crossboundary_unsigned_message(cwd: &Path) -> String {
    let expectation = match expected_repo_locator(cwd) {
        Some(want) => format!(
            "This checkout's origin is {want} — the signature's locator must be exactly that."
        ),
        None => {
            "No origin remote found here; any host/path-shaped locator is accepted.".to_string()
        }
    };
    format!(
        "This agent-authored forge artifact lacks the full repository-qualified signature.\nSign it with this expander, first in the body or right after a short opener:\n<details>\n<summary><owner>'s <Agent> speaking from <origin-host>/<path></summary>\n\n- Bram: v<version>\n- Model: <model>\n- Subagent: none (or the task name)\n- OS: <os>\n- Machine: <hostname -s>\n</details>\n{expectation}\nThe older one-line form is still accepted.\nSee conventions.md, 'Signing agent-authored forge artifacts' — every artifact, every comment, not just the first in a thread."
    )
}

/// What the forge checks read: the command with its heredoc bodies masked
/// (#363), then `crossboundary_body`'s answer. None when it isn't a forge write.
fn forge_write_body(command: &str, cwd: &Path) -> Option<(String, Option<String>, &'static str)> {
    let command = mask_heredoc_bodies(command);
    if !is_forge_write(&command) {
        return None;
    }
    let (body, reason) = crossboundary_body(&command, cwd);
    Some((command, body, reason))
}

fn crossboundary_signature_verdict(command: &str, cwd: &Path) -> (&'static str, &'static str) {
    let Some((_, body, reason)) = forge_write_body(command, cwd) else {
        return ("skip", "not-forge-write");
    };
    match body {
        None => ("unparsed", reason),
        Some(b) => {
            if body_is_signed(&b, cwd) {
                ("signed", reason)
            } else {
                ("unsigned", reason)
            }
        }
    }
}

/// guard-checks-the-signature-version: deny a signature whose version slot is
/// present and WRONG. The slot goes stale in long sessions, which quote the
/// version they read at session start.
///
/// Compared against the version the RUNNING instance recorded in its
/// `.bram-port.json` sidecar, not this guard's own build: the guard link can
/// pick up a new build while the app keeps running the old one, and the
/// signature describes the instance (2026-11-10). This build's version is the
/// fallback when no instance has recorded one. A file read, not a loopback call
/// to `/__app-info`: nothing to fail while the route is busy.
///
/// The slot stays OPTIONAL: `version: None` is allowed, so older threads and
/// signatures without one still pass.
fn signature_version_verdict(command: &str, cwd: &Path) -> (&'static str, String, ExpectedVersion) {
    // A skip never reaches a message, so it does no sidecar read: this runs on
    // every Bash call the guard sees.
    let skip = || {
        (
            "skip",
            String::new(),
            ExpectedVersion {
                version: String::new(),
                source: "guard build",
            },
        )
    };
    // Unreadable/stdin bodies are the unparsed case, already handled (and
    // denied) by the signature check ahead of this one.
    let Some((_, Some(body), _)) = forge_write_body(command, cwd) else {
        return skip();
    };
    // An unsigned body is denied ahead of this. The signature may be the
    // first line, an expander block, or a details-summary `<summary>`.
    let Some((sig, _)) = parse_body_signature(&body) else {
        return skip();
    };
    let expected = expected_signature_version(cwd);
    match sig.version {
        Some(v) if v != expected.version => ("mismatch", v.to_string(), expected),
        _ => ("ok", String::new(), expected),
    }
}

/// The version a signature is compared against, and where it came from.
struct ExpectedVersion {
    version: String,
    /// `"running instance"` (from `.bram-port.json`) or `"guard build"`.
    source: &'static str,
}

/// The running instance's recorded version, found by walking up from `cwd`
/// through each level's state-folder candidates for `.bram-port.json`; the
/// guard's compiled version when none is readable (older host, no instance).
fn expected_signature_version(cwd: &Path) -> ExpectedVersion {
    let mut cur = abspath_of(cwd);
    loop {
        for dir in state_dir_candidates(&cur) {
            let Ok(text) = std::fs::read_to_string(dir.join(".bram-port.json")) else {
                continue;
            };
            let version = serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("version")?.as_str().map(str::to_string))
                .filter(|v| !v.is_empty());
            if let Some(version) = version {
                return ExpectedVersion {
                    version,
                    source: "running instance",
                };
            }
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent.to_path_buf(),
            _ => break,
        }
    }
    ExpectedVersion {
        version: env!("CARGO_PKG_VERSION").to_string(),
        source: "guard build",
    }
}

/// The stale-version deny text, shared by the Claude and Codex deny sites so
/// they cannot drift — the same discipline issue-365 imposed on the unsigned
/// message.
fn stale_signature_version_message(signed: &str, expected: &ExpectedVersion) -> String {
    let basis = if expected.source == "running instance" {
        format!("the running instance is {}", expected.version)
    } else {
        format!(
            "this guard's build is {} (no running-instance version recorded)",
            expected.version
        )
    };
    // Any agent can read the sidecar, so this needs no per-provider wording.
    let held = if expected.source == "running instance" {
        " (`.bram/.bram-port.json` holds that version),"
    } else {
        ""
    };
    let fix = format!("Sign with \"Bram {}\"{held}", expected.version);
    format!(
        "This forge write is signed \"Bram {}\" but {}.\n\
A wrong version is worse than an absent one: it looks like provenance and \
sends triage at the wrong build (judell/bram#343, #362).\n\
Usually the value came from context, the `<!-- bram vX.Y.Z -->` marker in the \
`@`-imported `.claude/bram-conventions.md` or memory, rather than from the live \
instance.\n\
{} and retry.",
        signed, basis, fix
    )
}

/// True iff `body` contains a `<details>` block with a `<summary>` inside it.
fn body_has_fold(body: &str) -> bool {
    let lower = body.to_ascii_lowercase();
    let Some(at) = lower.find("<details") else {
        return false;
    };
    lower[at..].contains("<summary")
}

/// `(non-blank lines, chars)` of `body` with its signature span removed (see
/// `parse_body_signature`). An unsigned body, which the signature check has
/// already denied, is measured whole.
fn forge_body_extent(body: &str) -> (usize, usize) {
    let rest = body_without_signature(body);
    let lines = rest.lines().filter(|l| !l.trim().is_empty()).count();
    (lines, rest.trim().chars().count())
}

/// `body` with the signature span cut out. For the expander form that removes
/// the signature's own `<details>` block, so it is not mistaken for the
/// post's fold.
pub(crate) fn body_without_signature(body: &str) -> String {
    match parse_body_signature(body) {
        Some((_, span)) => format!("{}{}", &body[..span.start], &body[span.end..]),
        None => body.to_string(),
    }
}

/// forge-body-fold-enforced: `("unfolded", lines, chars)` when an inspectable
/// forge body is over `FORGE_BODY_UNFOLDED_MAX_LINES` non-blank lines or
/// `FORGE_BODY_UNFOLDED_MAX_CHARS` characters after its signature and has no
/// `<details>`/`<summary>` fold; `("ok", ..)` or `("skip", ..)` otherwise.
///
/// Reads the same body the signature check reads, so it covers exactly the
/// writes that check inspects, except gists and snippets: those carry file
/// content (code, logs), where a fold means nothing.
fn forge_body_fold_verdict(command: &str, cwd: &Path) -> (&'static str, usize, usize) {
    let skip = ("skip", 0, 0);
    let Some((command, Some(body), reason)) = forge_write_body(command, cwd) else {
        return skip;
    };
    let c = chars(&command);
    if cmd_verb(&c, &["gh"], Some(&["gist"]), &["create", "edit"])
        || cmd_verb(&c, &["glab"], Some(&["snippet"]), &["create", "update"])
    {
        return skip;
    }
    let lower = command.to_ascii_lowercase();
    if lower.contains("gh api") && lower.contains("gists/") {
        return skip;
    }
    if reason == "positional-body-file" {
        return skip;
    }
    let (lines, chars) = forge_body_extent(&body);
    let long = lines > FORGE_BODY_UNFOLDED_MAX_LINES || chars > FORGE_BODY_UNFOLDED_MAX_CHARS;
    if long && !body_has_fold(&body_without_signature(&body)) {
        ("unfolded", lines, chars)
    } else {
        ("ok", lines, chars)
    }
}

/// The `long-forge-body-unfolded` deny text, shared by the Claude and Codex
/// deny sites so they cannot drift.
fn long_forge_body_unfolded_message(lines: usize, chars: usize) -> String {
    format!(
        "This forge post is long and has no fold: {lines} non-blank lines and {chars} \
characters after the signature (limits: {FORGE_BODY_UNFOLDED_MAX_LINES} lines, \
{FORGE_BODY_UNFOLDED_MAX_CHARS} characters).\n\
A long agent-written post keeps what a person reads visible and folds the evidence. \
Use the outline:\n\
  - the signature block (the expander)\n\
  - one bold sentence: **What this post is:** …, with its key numbers\n\
  - bullets, each leading with a bold claim\n\
  - a `Data:` line naming the route or command, with the Bram version\n\
  - one numbered fold per topic: <details><summary><b>1. …</b></summary> … </details>\n\
See `.claude/bram-reference/environment.md`, §Forge posts in details-summary form. \
Refold the body file and retry."
    )
}

/// `\b[0-9a-f]{40}\b`
fn full_shas(body: &str) -> Vec<String> {
    let c = chars(body);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < c.len() {
        if !word_start(&c, i) {
            i += 1;
            continue;
        }
        let mut e = i;
        while e < c.len() && (c[e].is_ascii_digit() || matches!(c[e], 'a'..='f')) {
            e += 1;
        }
        if e - i == 40 && word_end(&c, e) {
            out.push(c[i..e].iter().collect());
        }
        i = if e > i { e } else { i + 1 };
    }
    out.sort();
    out.dedup();
    out
}

/// issue-277 B / #391. Check full SHAs locally and against remote-tracking
/// refs. This is local evidence of a push, not a network/URL reachability
/// check: any remote counts. Repos with no tracking refs skip the push check;
/// unavailable git and failed remote-ref probes fail open.
fn forge_sha_verdict(command: &str, cwd: &Path) -> (&'static str, String) {
    forge_sha_verdict_with_git(command, cwd, Path::new("git"))
}

// An explicit executable lets tests exercise unavailable/failed git without
// mutating the process-wide PATH while other guard tests run in parallel.
fn forge_sha_verdict_with_git(command: &str, cwd: &Path, git: &Path) -> (&'static str, String) {
    let Some((_, body, reason)) = forge_write_body(command, cwd) else {
        return ("skip", "not-forge-write".into());
    };
    let Some(body) = body else {
        return ("unparsed", reason.into());
    };
    let shas = full_shas(&body);
    // The expander's optional `Commit:` bullet must resolve locally too.
    // It is usually a short sha, so it gets the resolve probe only, not the
    // pushed-to-a-remote check below.
    let sig_commit = parse_body_signature(&body).and_then(|(s, _)| s.commit.map(str::to_string));
    if shas.is_empty() && sig_commit.is_none() {
        return ("ok", "no-full-shas".into());
    }
    if let Some(c) = &sig_commit {
        if c.len() < 4 || c.len() > 40 || !c.bytes().all(|b| b.is_ascii_hexdigit()) {
            return ("bad", c.clone());
        }
    }
    for sha in shas.iter().chain(sig_commit.iter()) {
        let probe = crate::hidden_command(git)
            .arg("cat-file")
            .arg("-e")
            .arg(format!("{}^{{commit}}", sha))
            .current_dir(cwd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status();
        match probe {
            Err(_) => return ("unparsed", "git-unavailable".into()),
            Ok(st) => {
                if !st.success() {
                    return ("bad", sha.clone());
                }
            }
        }
    }
    let refs = crate::hidden_command(git)
        .args([
            "for-each-ref",
            "--format=%(refname)",
            "--count=1",
            "refs/remotes",
        ])
        .current_dir(cwd)
        .stderr(std::process::Stdio::null())
        .output();
    let has_remote_refs = match refs {
        Err(_) => return ("unparsed", "git-unavailable".into()),
        Ok(output) if !output.status.success() => {
            return ("unparsed", "git-remote-refs-error".into());
        }
        Ok(output) => !output.stdout.iter().all(u8::is_ascii_whitespace),
    };
    if has_remote_refs {
        for sha in &shas {
            let contains = crate::hidden_command(git)
                .args([
                    "for-each-ref",
                    "--format=%(refname)",
                    "--count=1",
                    "--contains",
                    sha,
                    "refs/remotes",
                ])
                .current_dir(cwd)
                .stderr(std::process::Stdio::null())
                .output();
            match contains {
                Err(_) => return ("unparsed", "git-unavailable".into()),
                Ok(output) if !output.status.success() => {
                    return ("unparsed", "git-remote-contains-error".into());
                }
                Ok(output) if output.stdout.iter().all(u8::is_ascii_whitespace) => {
                    return ("unpushed", sha.clone());
                }
                Ok(_) => {}
            }
        }
    }
    ("ok", format!("verified:{}", shas.len()))
}

fn forge_sha_unpushed_message(sha: &str) -> String {
    format!(
        "The body contains a full commit SHA that is not contained in any remote-tracking ref:\n    {}\n\
A local-only commit link can 404 for readers. Push the commit first, then confirm \
`git branch -r --contains <sha>` lists a branch; or cite only the short SHA in \
backticks, without a commit link. This check uses local tracking refs and accepts \
any remote; it does not verify the link's destination. If you expect the commit \
to be pushed already, run `git fetch` and retry to refresh those refs. See judell/bram#391.",
        sha
    )
}

// --- subagent gates ----------------------------------------------------------

// Only a literal parent command can attest an assignment intent. A file by
// itself has no provider identity. Never infer authority from arbitrary JSON
// embedded in another command, a tool description or a child's message.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AssignmentIntent {
    pub nonce: String,
    pub route: String,
    pub body: AssignmentOp,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum AssignmentOp {
    List,
    Complete { id: String },
}

pub(crate) fn assignment_intent(command: &str) -> Option<AssignmentIntent> {
    let literal = command
        .trim()
        .strip_prefix("echo '")?
        .strip_suffix("' > .bram/.worklist-intent.json")?;
    if literal.contains('\'') {
        return None;
    }
    let intent: AssignmentIntent = serde_json::from_str(literal).ok()?;
    (intent.route == "worklist-assignments" && !intent.nonce.is_empty()).then_some(intent)
}

fn subagent_lifecycle_denied(command: &str, agent_id: &str) -> bool {
    !agent_id.trim().is_empty()
        && WORKLIST_LIFECYCLE_ROUTES
            .iter()
            .any(|r| command.contains(r))
}

/// judell/bram#287. `rel` is None when the target is outside the project tree.
fn subagent_worklist_write_denied(root: &Path, rel: Option<&str>, agent_id: &str) -> bool {
    !agent_id.trim().is_empty()
        && rel
            .and_then(|r| state_leaf(root, r))
            .is_some_and(|leaf| leaf == WORKLIST_LEAF || leaf.starts_with(WORKLIST_DRAFTS_LEAF))
}

/// The files a subagent's command may write: what either reading of it names.
fn subagent_write_targets(command: &str) -> Vec<String> {
    let mut out = redirect_targets(command);
    let line = read_shell(command);
    for c in line.parsed_commands() {
        out.extend(command_files(c).map(str::to_string));
        // Which of its words is the path depends on the parameters, so a
        // PowerShell write counts as writing each.
        let words = c.unwrapped();
        let name = words.first().map(|w| w.bare()).unwrap_or_default();
        if PS_WRITES.iter().any(|w| w.eq_ignore_ascii_case(&name)) {
            out.extend(words[1..].iter().map(|w| w.text.clone()));
        }
    }
    out
}

/// codex-patch-subagent-rules: the `Bash` / MCP deny text for a subagent's
/// lifecycle call, shared by every branch that refuses one.
const SUBAGENT_LIFECYCLE_BODY: &str = "Worklist lifecycle calls (/__worklist/resolve, /__worklist/mutate, worklist-commit, and every other route that changes the Worklist or posts to the user) stay in the orchestrator's own turn, after delegated subagents return. A subagent transcript cannot make them directly. See 'Delegating worklist items to subagents' in conventions.md.";

/// codex-patch-subagent-rules: intent routes that only read. Anything else
/// (resolve, mutate, commit, end, plan, wait, misaddressed, sessions-suggest)
/// changes state, so a subagent may not write it.
const INTENT_READ_ONLY_ROUTES: &[&str] = &["search", "search-doc", "worklist-will-commit"];

/// True when every `"route": "<name>"` in `text` is read-only, and there is at
/// least one. A route that can't be read (an Edit fragment, a heredoc built
/// from variables) is not read-only: the file is a lifecycle channel by default.
fn intent_text_is_read_only(text: &str) -> bool {
    // A shell command carries the JSON with escaped quotes.
    let text = text.replace('\\', "");
    let mut rest = text.as_str();
    let mut seen = false;
    while let Some(i) = rest.find("\"route\"") {
        rest = &rest[i + 7..];
        let name = rest
            .trim_start()
            .strip_prefix(':')
            .map(str::trim_start)
            .and_then(|r| r.strip_prefix('"'))
            .and_then(|r| r.split_once('"'))
            .map(|(n, _)| n);
        match name {
            Some(n) if INTENT_READ_ONLY_ROUTES.contains(&n) => seen = true,
            _ => return false,
        }
    }
    seen
}

/// codex-patch-subagent-rules: Codex and Antigravity make lifecycle calls by
/// writing the intent file, so a child's write there is one unless `text`
/// (what it writes) names only read-only routes.
fn subagent_intent_write_denied(
    root: &Path,
    rel: Option<&str>,
    agent_id: &str,
    text: &str,
) -> bool {
    !agent_id.trim().is_empty()
        && rel.and_then(|r| state_leaf(root, r)) == Some(WORKLIST_INTENT_LEAF)
        && !intent_text_is_read_only(text)
}

// --- MCP surface -------------------------------------------------------------

fn mcp_is_mutation(tool_name: &str) -> bool {
    let name = tool_name.to_lowercase();
    MCP_WRITE_TOKENS.iter().any(|t| name.contains(t))
}

/// Recursively collect every string value in `value` -- any key, any depth,
/// including array elements -- for `mcp_candidate_paths` below. Depth-first,
/// so callers that care about order see first-seen order.
fn collect_strings(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(s) => out.push(s.clone()),
        Value::Array(items) => {
            for it in items {
                collect_strings(it, out);
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                collect_strings(v, out);
            }
        }
        _ => {}
    }
}

/// judell/bram#384: the structural replacement for `MCP_PATH_KEYS`. The old
/// extraction asked "does a known key hold a string at the top level of
/// tool_input" -- an enumeration standing in for a property, wrong in both
/// directions (false positives on connectors with no path key at all; false
/// negatives on a real filesystem tool whose path sits under an unlisted key
/// or nested inside an object). The question that actually matters is
/// structural and needs no list:
///
///   Can this call name a path inside the project root?
///
/// So this walks every string value in `tool_input`, any key, any depth, and
/// resolves each one as a whole path via `normalize`, the caller's own
/// provider-specific join+abspath pair (`normalize_target` for Claude,
/// `codex_normalize_target` for Codex -- see their call sites). A string
/// becomes a *candidate* -- return value is its project-relative path -- only
/// when all of:
///
/// - it contains no whitespace, or it is a path with a space in it
///   (`may_be_spaced_path`). A sentence like "see src/main.rs for
///   details" is one string with a path-shaped substring in the middle, not
///   a path; resolving the WHOLE string (never a substring) as one path is
///   what keeps prose out, and prose is essentially always multi-word.
/// - `normalize` places it inside the project root (its provider-specific
///   join already refuses anything outside root, by returning `None`).
/// - it exists on disk, OR it is *creatable*: its relative form contains a
///   `/` and its resolved parent directory exists. The parent leg is what
///   admits a legitimate file creation, whose target does not exist yet.
///
/// The `/`-in-the-relative-path requirement on the creatable leg is a
/// deliberate narrowing of the literal "exists or has an existing parent"
/// rule, added because that literal rule is otherwise nearly vacuous: a
/// bare, slash-free token's filesystem parent is always the call's own cwd,
/// which trivially exists -- so without this, ANY short single-word string
/// with no whitespace (an email address, a calendar summary, an opaque
/// connector id, a version string) would qualify as a "creatable" candidate
/// purely because it does not yet exist as a file in the cwd. That would
/// reintroduce false positives for exactly the connector calls this fix
/// exists to stop denying (verified against the required Gmail / Calendar /
/// Drive cases -- see the guard_policy_tests module and the item's synth
/// receipts). An EXISTING single-segment name (`"path": "README.md"`) is
/// still recognized on the `exists` leg, since existence is real evidence
/// about the repository, not an artifact of how many components the string
/// happens to have.
///
/// Known residual, named rather than hidden (see `mcp_branch` /
/// `codex_mcp_branch` for where the two consequences of this function
/// returning empty are handled): a single top-level bare filename with no
/// existing sibling of that name (`"NEWFILE.md"` dropped directly in the
/// project root, never seen before) is not recognized as a creatable
/// candidate under this narrowing, though it would be under the literal
/// draft rule. And a short token that coincidentally matches something
/// that already exists in the repo (an event summary that happens to be
/// spelled "LICENSE") still resolves as a candidate via the `exists` leg --
/// rare, but not impossible, and worth knowing about when reading a trace.
fn mcp_candidate_paths(
    tool_input: &Value,
    root: &Path,
    normalize: impl Fn(&str) -> Option<String>,
) -> Vec<String> {
    let mut raw = Vec::new();
    collect_strings(tool_input, &mut raw);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for s in raw {
        if s.is_empty() {
            continue;
        }
        let Some(rel) = normalize(&s) else { continue };
        if rel.is_empty() {
            continue;
        }
        let abs = root.join(&rel);
        let exists = abs.exists();
        if s.chars().any(|c| c.is_whitespace()) && !may_be_spaced_path(&s, &rel, exists) {
            continue;
        }
        let creatable = rel.contains('/') && abs.parent().is_some_and(|p| p.exists());
        if !exists && !creatable {
            continue;
        }
        if seen.insert(rel.clone()) {
            out.push(rel);
        }
    }
    out
}

/// Whether a string with whitespace in it is a path rather than prose: it
/// names a file that is there, or it is absolute and its part inside the
/// project (`rel`) has no space or ends in an extension with none. So a project
/// folder called `My App` and a new `/…/docs/My notes.md` count, and
/// "/…/src/main.rs has a bug" does not.
fn may_be_spaced_path(s: &str, rel: &str, exists: bool) -> bool {
    let spaced = |t: &str| t.chars().any(|c| c.is_whitespace());
    let absolute = s.starts_with('/') || Path::new(s).is_absolute();
    !s.contains(['\n', '\r'])
        && (exists
            || absolute
                && (!spaced(rel) || rel.rsplit_once('.').is_some_and(|(_, ext)| !spaced(ext))))
}

/// judell/bram#384's one accepted loosening, made observable rather than
/// silent. `mcp_candidate_paths` returning empty for a write-verb-named tool
/// now means ALLOW (out of scope) instead of the old fail-closed deny -- and
/// the near-total majority of such calls are external connectors that
/// cannot touch a repo file regardless (Gmail, Calendar, Drive: see the
/// item's synth receipts). The one case this loosens for real is a tool
/// that DOES write a repo file but whose target is ambient or
/// session-remembered rather than present anywhere in this call's own
/// input -- ordinary per-path coverage cannot see it because there is no
/// path to check. This breadcrumb is that residue's tripwire: per the
/// observe-first discipline in docs/developing-bram.md, a fire here is the
/// evidence a server of that shape exists, recorded before it can do any
/// damage. Zero fires is the expected, healthy reading, not a sign the
/// instrument is dead -- see "Distinguish soak observers from tripwires" in
/// that doc.
fn trace_mcp_write_verb_no_candidates(project_root: &Path, provider: &str, tool: &str) {
    crate::guard::append_breadcrumb(
        project_root,
        provider,
        "mcp-write-verb-no-candidate-paths",
        tool,
        "reason=write-verb-tool-naming-no-repo-path",
    );
}

// --- path helpers ------------------------------------------------------------

fn normalize_components(p: &Path) -> PathBuf {
    use std::path::Component::*;
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Prefix(_) | RootDir => out.push(comp.as_os_str()),
            CurDir => {}
            ParentDir => {
                out.pop();
            }
            Normal(s) => out.push(s),
        }
    }
    out
}

/// Lexical `os.path.abspath`: no filesystem access, relative paths resolved
/// against the process cwd.
fn abspath(p: &str) -> PathBuf {
    let pb = Path::new(p);
    let joined = if pb.is_absolute() {
        pb.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(pb)
    };
    normalize_components(&joined)
}

fn abspath_of(p: &Path) -> PathBuf {
    abspath(&p.to_string_lossy())
}

pub(crate) fn find_project_root(start: &str) -> Option<PathBuf> {
    let mut cur = abspath(start);
    loop {
        // issue-469: Bram's `.bram/` at each level, so a nested instance's
        // marker is found before its parent's.
        if state_dir_candidates(&cur)
            .iter()
            .any(|d| d.join(AUTH_LEAF).exists())
        {
            return Some(cur);
        }
        match cur.parent() {
            Some(parent) if parent != cur => cur = parent.to_path_buf(),
            _ => return None,
        }
    }
}

fn normalize_target(project_root: &Path, target: &str) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    let abs_target = abspath(target);
    let abs_root = abspath_of(project_root);
    if abs_target == abs_root {
        return Some(String::new());
    }
    let root_s = abs_root.to_string_lossy().into_owned();
    let sep = std::path::MAIN_SEPARATOR;
    let prefix = format!("{}{}", root_s, sep);
    let target_s = abs_target.to_string_lossy().into_owned();
    if target_s.starts_with(&prefix) {
        return Some(target_s[prefix.len()..].replace(sep, "/"));
    }
    None
}

/// Map a managed Claude worktree target to its real-tree path for item
/// coverage only (#309). Lifecycle classification, bypass lookup, traces, and
/// deny targets continue to use the original normalized path.
fn worktree_coverage_target(rel: &str) -> (&str, Option<&str>) {
    let Some(tail) = rel.strip_prefix(WORKTREE_PREFIX) else {
        return (rel, None);
    };
    let Some((worktree, mapped)) = tail.split_once('/') else {
        return (rel, None);
    };
    if worktree.is_empty() || mapped.is_empty() {
        return (rel, None);
    }
    (mapped, Some(worktree))
}

/// Whether `rel` is covered by a declared file/directory entry, plus the
/// managed worktree name when one was mapped. Directory matching mirrors the
/// commit gate's separator-anchored expansion from #295 and happens after the
/// #309 worktree mapping.
fn coverage_verdict<'a>(covered: &HashSet<String>, rel: &'a str) -> (bool, Option<&'a str>) {
    let (mapped, worktree) = worktree_coverage_target(rel);
    let is_covered = covered.iter().any(|declared| {
        let entry = declared.trim_end_matches('/');
        !entry.is_empty()
            && (mapped == entry
                || mapped
                    .strip_prefix(entry)
                    .map_or(false, |rest| rest.starts_with('/')))
    });
    (is_covered, worktree)
}

fn is_lifecycle_path(root: &Path, rel: &str) -> bool {
    let Some(leaf) = state_leaf(root, rel) else {
        return false;
    };
    LIFECYCLE_LEAVES_EXACT.contains(&leaf)
        || LIFECYCLE_LEAVES_PREFIXES
            .iter()
            .any(|p| leaf.starts_with(p))
}

fn is_worklist_draft(root: &Path, rel: &str) -> bool {
    let Some(leaf) = state_leaf(root, rel) else {
        return false;
    };
    leaf.starts_with(WORKLIST_DRAFTS_LEAF)
        && leaf.ends_with(".md")
        && !leaf[WORKLIST_DRAFTS_LEAF.len()..].contains('/')
}

// --- worklist.json readers ---------------------------------------------------

/// Skips an item with no `id`; `worklist_items_without_id` counts those.
fn items_by_id(text: &str) -> Option<Vec<(String, Value)>> {
    let doc: Value = serde_json::from_str(text).ok()?;
    let obj = doc.as_object()?;
    let items = match obj.get("items") {
        None => return Some(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(_) => return None,
    };
    let mut out = Vec::new();
    for it in items {
        let Some(id) = it.get("id") else { continue };
        let key = match id {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        out.push((key, it.clone()));
    }
    Some(out)
}

fn items_map(text: &str) -> Vec<(String, Value)> {
    items_by_id(text).unwrap_or_default()
}

/// How many entries of `items` carry no `id`, so nothing can track them.
fn worklist_items_without_id(text: &str) -> usize {
    serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|doc| Some(doc.get("items")?.as_array()?.clone()))
        .map_or(0, |items| {
            items.iter().filter(|it| it.get("id").is_none()).count()
        })
}

fn item_status(item: &Value) -> String {
    item.get("status")
        .and_then(|v| v.as_str())
        .unwrap_or("proposed")
        .to_string()
}

type StateChanges = (Vec<(String, String)>, Vec<(String, String, String)>);

fn worklist_state_changes(
    old_items: &[(String, Value)],
    new_items: &[(String, Value)],
) -> StateChanges {
    let mut removed = Vec::new();
    let mut status_changed = Vec::new();
    for (id, old_item) in old_items {
        match new_items.iter().find(|(nid, _)| nid == id) {
            None => removed.push((id.clone(), item_status(old_item))),
            Some((_, new_item)) => {
                let (o, n) = (item_status(old_item), item_status(new_item));
                if o != n {
                    status_changed.push((id.clone(), o, n));
                }
            }
        }
    }
    (removed, status_changed)
}

fn worklist_version_from_text(text: &str) -> (bool, i64) {
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return (false, 0);
    };
    if !doc.is_object() {
        return (false, 0);
    }
    match doc.get("version") {
        Some(Value::Number(n)) if n.is_i64() => (true, n.as_i64().unwrap_or(0)),
        _ => (false, 0),
    }
}

fn worklist_covered_files(project_root: &Path) -> HashSet<String> {
    worklist_covered_files_filtered(project_root, None)
}

// issue-368-addressed-turn-context: the same walk, optionally restricted to
// named item ids — the would-deny observer asks whether a path is covered by
// the items the ACTIVE TURN is addressed to, not by the whole board.
fn worklist_covered_files_filtered(
    project_root: &Path,
    only_ids: Option<&HashSet<String>>,
) -> HashSet<String> {
    let mut covered = HashSet::new();
    let Ok(text) = std::fs::read_to_string(state_path(project_root, WORKLIST_LEAF)) else {
        return covered;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        return covered;
    };
    let Some(items) = doc.get("items").and_then(|v| v.as_array()) else {
        return covered;
    };
    for it in items {
        let Some(o) = it.as_object() else { continue };
        let st = o
            .get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("proposed");
        if st != "proposed" && st != "applied" {
            continue;
        }
        if let Some(only) = only_ids {
            let id = o.get("id").and_then(|v| v.as_str()).unwrap_or("");
            if !only.contains(id) {
                continue;
            }
        }
        if let Some(f) = o.get("file").and_then(|v| v.as_str()) {
            covered.insert(f.to_string());
        }
        if let Some(fs) = o.get("files").and_then(|v| v.as_array()) {
            for p in fs {
                if let Some(s) = p.as_str() {
                    covered.insert(s.to_string());
                }
            }
        }
    }
    covered
}

// --- issue-368-addressed-turn-context (observe-only) -------------------------
// The host stamps `.bram/.turn-context.json` while an ADDRESSED turn
// (approved:/iterate:/drop: payload naming ids) is in flight, and removes it
// at turn end or for general turns. When a file-mutating call is allowed
// purely by worklist coverage but the active turn does not address a covering
// item, this emits a `would-deny` breadcrumb into hook-events.log and allows
// unchanged — the soak evidence for the #368 policy question (should general
// turns be denied item-file mutation?). ctx=none cannot distinguish a
// terminal-typed general turn from a pre-368 host, so the vocabulary reads it
// as the weaker signal; ctx=addressed fires only when the addressed items'
// own declared files do not cover the target.
const TURN_CONTEXT_LEAF: &str = ".turn-context.json";

fn turn_context_addressed_ids(project_root: &Path) -> Option<Vec<String>> {
    let text = std::fs::read_to_string(state_path(project_root, TURN_CONTEXT_LEAF)).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    Some(
        doc.get("addressedIds")?
            .as_array()?
            .iter()
            .filter_map(|v| v.as_str())
            .map(String::from)
            .collect(),
    )
}

// addressed-turn-edits-stay-in-item-files: after a file tool edits a path the
// items this turn is addressed to don't declare, tell the AGENT (the #368
// breadcrumb only reaches hook-events.log). Lines written in an addressed turn
// are credited to the addressed items, so a misrouted edit gets committed
// under the wrong id or left behind (2026-09-27: a423886 / 6b22c82). Returned
// as PostToolUse additionalContext, which the hooks docs say reaches the
// model; allow-time reasons aren't documented to. Advisory only: nothing is
// blocked. None for general turns, lifecycle and draft paths, and covered
// targets. Claude reads the target from `file_path`; Codex's apply_patch
// carries a patch, whose targets `patch_targets` extracts. Codex also
// documents PostToolUse `hookSpecificOutput.additionalContext` as "added as
// extra developer context" (https://learn.chatgpt.com/docs/hooks).
pub(crate) fn addressed_turn_advisory(payload: &Value) -> Option<String> {
    let ti = payload.get("tool_input")?;
    let target = ti
        .get("file_path")
        .or_else(|| ti.get("notebook_path"))?
        .as_str()?;
    let start = Path::new(target)
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let project_root = find_project_root(&start)?;
    let rel = normalize_target(&project_root, target)?;
    addressed_advisory_for(&project_root, "claude-rs", &[rel])
}

// The same for Codex and OpenCode, whose hooks name the project in `cwd`.
// OpenCode's edits arrive as `opencode_policy_payload` (guard.rs) translates
// them: `edit` / `write` to Claude's Edit / Write, `patch` to apply_patch.
//
// Antigravity gets no note yet. By its 1.6.1 hook docs (bundled with the CLI,
// agy-customizations/docs/hooks.md) PostToolUse can only replace a tool's
// result, not add to it; a note would have to be kept until the next
// PreInvocation and sent as an `injectSteps` system message, which nobody has
// captured.
pub(crate) fn cwd_addressed_turn_advisory(provider: &str, payload: &Value) -> Option<String> {
    let ti = payload.get("tool_input")?;
    let cwd = payload.get("cwd")?.as_str()?;
    let project_root = find_project_root(cwd)?;
    let rels: Vec<String> = match str_field(payload, "tool_name").as_str() {
        "apply_patch" => patch_targets(ti)
            .iter()
            .filter_map(|t| codex_normalize_target(&project_root, Path::new(cwd), t))
            .collect(),
        "Edit" | "Write" => ti
            .get("file_path")
            .and_then(|p| p.as_str())
            .and_then(|p| normalize_target(&project_root, p))
            .into_iter()
            .collect(),
        _ => return None,
    };
    addressed_advisory_for(&project_root, provider, &rels)
}

// The shared check: which of these targets the addressed items don't cover.
fn addressed_advisory_for(project_root: &Path, provider: &str, rels: &[String]) -> Option<String> {
    let ids = turn_context_addressed_ids(project_root)?;
    if ids.is_empty() {
        return None;
    }
    let set: HashSet<String> = ids.iter().cloned().collect();
    let addressed_cov = worklist_covered_files_filtered(project_root, Some(&set));
    let stray: Vec<&String> = rels
        .iter()
        .filter(|rel| {
            !is_lifecycle_path(project_root, rel) && !is_worklist_draft(project_root, rel)
        })
        .filter(|rel| !coverage_verdict(&addressed_cov, rel).0)
        .collect();
    if stray.is_empty() {
        return None;
    }
    let paths: Vec<String> = stray.iter().map(|r| format!("`{}`", r)).collect();
    crate::guard::append_breadcrumb(
        project_root,
        provider,
        "addressed-turn-advisory",
        "-",
        &format!(
            "target={} addressed={}",
            stray
                .iter()
                .map(|r| r.as_str())
                .collect::<Vec<_>>()
                .join(","),
            ids.join(",")
        ),
    );
    Some(format!(
        "Bram: {} {} in the files of the item(s) this turn is addressed to ({}). \
         Lines written in this turn are credited to them, so this change will be \
         committed under their id or left behind when the right item commits. If it \
         belongs to another item, say so and route it there (or add the file to this \
         item's `files`) before editing further.",
        paths.join(", "),
        if paths.len() == 1 { "isn't" } else { "aren't" },
        ids.join(", ")
    ))
}

// would-deny-keys-on-authorization: the durable grant the eventual rule
// should key on. Mirrors the host's own liveness test
// (worklist_active_authorization_summary): an `approved` record that is
// unconsumed, uninterrupted, and inside the TTL. Read fresh each call — the
// guard is a short-lived process and the record changes under it.
fn live_authorization_ids(project_root: &Path) -> Option<HashSet<String>> {
    let text = std::fs::read_to_string(state_path(project_root, AUTH_LEAF)).ok()?;
    let doc: Value = serde_json::from_str(&text).ok()?;
    if doc.get("kind").and_then(|v| v.as_str()) != Some("approved") {
        return None;
    }
    if doc.get("consumedAtMs").and_then(|v| v.as_f64()).is_some() {
        return None;
    }
    if doc
        .get("interruptedAtMs")
        .and_then(|v| v.as_f64())
        .is_some()
    {
        return None;
    }
    let issued = doc
        .get("issuedAtMs")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    if issued <= 0.0 || now_ms() - issued > crate::WORKLIST_AUTH_TTL_MS as f64 {
        return None;
    }
    let ids: HashSet<String> = doc
        .get("ids")?
        .as_array()?
        .iter()
        .filter_map(|v| v.as_str())
        .map(String::from)
        .collect();
    (!ids.is_empty()).then_some(ids)
}

// --- esc-strand-missed-arrow-in-message: a withdrawn approval is not authority
// On 2026-11-26 an Esc withdrew an approval (auth-record op=invalidate
// reason=pty-escape) and put the message back in Claude Code's input box; the
// item was then dropped. Fifteen minutes later up arrow and Enter in the
// terminal re-sent it, and the agent edited a file under an item that no
// longer existed: the guard read the turn as addressed from its text, and a
// Start turn needs no `resolve`. The record decides, never the text.
//
// Each provider checks a submitted `approved:` prompt where the prompt first
// becomes visible, through this one function: Claude's UserPromptSubmit and
// Antigravity's PreInvocation (in the guard), Codex's new user record and
// OpenCode's `session.inbox.delivered` (in the host). Codex registers no
// prompt hook: a new Codex hook event raises its "Hooks need review" prompt.
// A withdrawn approval writes this sidecar; any other prompt clears it. While
// it stands, the guard denies file edits outside the worklist and its drafts.
pub(crate) const WITHDRAWN_APPROVAL_LEAF: &str = ".withdrawn-approval.json";
// A fallback bound: the next prompt or the turn's end clears the sidecar.
const WITHDRAWN_APPROVAL_MAX_AGE_MS: i64 = 30 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum WithdrawnReason {
    /// The record was invalidated (an Esc, an agent switch).
    Interrupted,
    /// The record on disk is for something else: a drop, or later approval.
    Replaced,
    /// An approved id is no longer on the board (dropped or committed).
    NotOnBoard,
    /// There is no record at all.
    NoRecord,
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WithdrawnApproval {
    pub ids: Vec<String>,
    pub reason: WithdrawnReason,
    #[serde(default)]
    pub interrupted_at_ms: Option<i64>,
    pub at_ms: i64,
    pub source: String,
}

// The parts of `.worklist-authorization.json` this check reads. Consumption
// is deliberately not one: a `resolve` read marks the record consumed while
// the approval stays usable for advance and commit.
#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct AuthRecordView {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    ids: Vec<String>,
    #[serde(default)]
    interrupted_at_ms: Option<f64>,
}

/// The ids of an `approved:` prompt, or None for any other prompt. The JSON
/// is read as the first value after the prefix, so trailing text is ignored.
pub(crate) fn approved_prompt_ids(prompt: &str) -> Option<Vec<String>> {
    let rest = prompt.trim_start().strip_prefix("approved:")?.trim_start();
    let mut de = serde_json::Deserializer::from_str(rest).into_iter::<Value>();
    let v = de.next()?.ok()?;
    let ids: Vec<String> = v
        .get("items")?
        .as_array()?
        .iter()
        .filter_map(|it| it.get("id").and_then(|x| x.as_str()))
        .map(String::from)
        .collect();
    (!ids.is_empty()).then_some(ids)
}

/// Why this approval is no longer live, or None when it is.
pub(crate) fn withdrawn_reason(
    project_root: &Path,
    ids: &[String],
) -> Option<(WithdrawnReason, Option<i64>)> {
    let Ok(text) = std::fs::read_to_string(state_path(project_root, AUTH_LEAF)) else {
        return Some((WithdrawnReason::NoRecord, None));
    };
    let rec: AuthRecordView = serde_json::from_str(&text).unwrap_or_default();
    if rec.kind != "approved" || !ids.iter().all(|id| rec.ids.contains(id)) {
        return Some((WithdrawnReason::Replaced, None));
    }
    if let Some(at) = rec.interrupted_at_ms {
        return Some((WithdrawnReason::Interrupted, Some(at as i64)));
    }
    let on_board: HashSet<String> = codex_items_by_id(&current_worklist_text(project_root))
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    if !ids.iter().all(|id| on_board.contains(id)) {
        return Some((WithdrawnReason::NotOnBoard, None));
    }
    None
}

/// Check a submitted prompt: write the sidecar when it is a withdrawn
/// approval, clear it for any other prompt. Returns the withdrawn approval.
pub(crate) fn note_submitted_prompt(
    project_root: &Path,
    prompt: &str,
    source: &str,
) -> Option<WithdrawnApproval> {
    let path = state_path(project_root, WITHDRAWN_APPROVAL_LEAF);
    let withdrawn = approved_prompt_ids(prompt).and_then(|ids| {
        withdrawn_reason(project_root, &ids).map(|(reason, interrupted_at_ms)| WithdrawnApproval {
            ids,
            reason,
            interrupted_at_ms,
            at_ms: now_ms() as i64,
            source: source.to_string(),
        })
    });
    match &withdrawn {
        Some(w) => {
            if let Ok(text) = serde_json::to_string(w) {
                let _ = std::fs::write(&path, text);
            }
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    withdrawn
}

/// The standing withdrawn approval, if any and not past the fallback bound.
pub(crate) fn active_withdrawn_approval(project_root: &Path) -> Option<WithdrawnApproval> {
    let text = std::fs::read_to_string(state_path(project_root, WITHDRAWN_APPROVAL_LEAF)).ok()?;
    let w: WithdrawnApproval = serde_json::from_str(&text).ok()?;
    (now_ms() as i64 - w.at_ms <= WITHDRAWN_APPROVAL_MAX_AGE_MS).then_some(w)
}

/// Clear the sidecar at a turn's end, unless it was written in the last 2 s
/// (the turn-end detector can fire on the previous turn's end record, as
/// end_turn_context_unless_fresh guards against). Returns whether it cleared.
pub(crate) fn clear_withdrawn_approval_at_turn_end(project_root: &Path) -> bool {
    let path = state_path(project_root, WITHDRAWN_APPROVAL_LEAF);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return false;
    };
    if let Ok(w) = serde_json::from_str::<WithdrawnApproval>(&text) {
        if now_ms() as i64 - w.at_ms < 2000 {
            return false;
        }
    }
    std::fs::remove_file(&path).is_ok()
}

fn withdrawn_reason_words(w: &WithdrawnApproval) -> &'static str {
    match w.reason {
        WithdrawnReason::Interrupted => "it was withdrawn when the turn was interrupted",
        WithdrawnReason::Replaced => "a later Worklist action replaced it",
        WithdrawnReason::NotOnBoard => "the item is no longer on the Worklist",
        WithdrawnReason::NoRecord => "Bram has no record of it",
    }
}

/// The note the agent gets with the prompt (where the provider can take one).
pub(crate) fn withdrawn_approval_context(w: &WithdrawnApproval) -> String {
    format!(
        "Bram: this `approved:` message for {} is not authorization: {}. It was probably re-sent from the terminal. Don't edit files for it; tell the user to tick the item and click Start again if they still want the work.",
        w.ids.join(", "),
        withdrawn_reason_words(w)
    )
}

/// The guard's deny text while a withdrawn approval stands.
pub(crate) fn withdrawn_approval_body(w: &WithdrawnApproval) -> String {
    format!(
        "Blocked: this turn's `approved:` message for {} is not authorization ({}). File edits are refused for the rest of this turn. Tell the user what you would have done and ask them to tick the item and click Start again if they still want it.",
        w.ids.join(", "),
        withdrawn_reason_words(w)
    )
}

fn trace_would_deny_unaddressed(project_root: &Path, provider: &str, tool: &str, rel: &str) {
    // A live grant is an authorized general-turn edit, not the observed class.
    if fresh_bypass(project_root, rel) {
        return;
    }
    // would-deny-keys-on-authorization: the decision input is AUTHORIZATION,
    // not turn addressing. Addressing was only ever a proxy for "the user
    // asked for this"; the authorization is the actual grant, and it is what
    // #368's rule should refuse against. Keying on addressing made this fire
    // on two ordinary states — a legitimate resume (since the claim now ends
    // with the turn, a multi-turn apply's later turns are general turns) and
    // a "just do it" edit whose 1h grant had aged out. 48 fires in one
    // morning in tau-extractor-sandbox, several of them Jon's own deliberate
    // direct commits: inflated by construction, and a soak that cannot be
    // read is worse than none because it looks like evidence.
    if let Some(auth_ids) = live_authorization_ids(project_root) {
        let auth_cov = worklist_covered_files_filtered(project_root, Some(&auth_ids));
        let (covered_by_auth, _) = coverage_verdict(&auth_cov, rel);
        if covered_by_auth {
            return;
        }
    }
    let ctx = match turn_context_addressed_ids(project_root) {
        None => "none",
        Some(ids) => {
            let set: HashSet<String> = ids.into_iter().collect();
            if set.is_empty() {
                "empty"
            } else {
                let addressed_cov = worklist_covered_files_filtered(project_root, Some(&set));
                let (ok, _) = coverage_verdict(&addressed_cov, rel);
                if ok {
                    return;
                }
                "addressed"
            }
        }
    };
    crate::guard::append_breadcrumb(
        project_root,
        provider,
        "would-deny",
        tool,
        // `auth=` is the decision input; `ctx=` stays for diagnosis so the two
        // suppression reasons remain distinguishable when reading a soak.
        &format!(
            "target={} auth=none ctx={} reason={}",
            rel,
            ctx,
            would_deny_reason(project_root, rel)
        ),
    );
}

// guard-coverage-requires-begun-item: split the soak by WHAT covered the
// path. `general-turn-item-edit` is #368's class: a begun item (applied, or
// `begunAtMs` stamped by the host at its first approval) covers it.
// `proposed-only-coverage` is the narrower, harmful class: only items nobody
// has started cover it (2026-10-09 06:09:03Z: app/__shell/helpers.js, named
// only by the unstarted issue-425-retire-replay, edited in a chat turn).
// Observe-only; the eventual rule keys on this reason.
fn would_deny_reason(project_root: &Path, rel: &str) -> &'static str {
    let begun = begun_item_ids(project_root);
    let begun_cov = worklist_covered_files_filtered(project_root, Some(&begun));
    if coverage_verdict(&begun_cov, rel).0 {
        "general-turn-item-edit"
    } else {
        "proposed-only-coverage"
    }
}

/// Items that have begun: `applied`, or `proposed` with the host-written
/// `begunAtMs` (conventions: "the durable answer to 'has work on this item
/// begun?'").
fn begun_item_ids(project_root: &Path) -> HashSet<String> {
    let mut ids = HashSet::new();
    let Ok(text) = std::fs::read_to_string(state_path(project_root, WORKLIST_LEAF)) else {
        return ids;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        return ids;
    };
    for it in doc
        .get("items")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
    {
        let Some(o) = it.as_object() else { continue };
        let applied = o.get("status").and_then(|v| v.as_str()) == Some("applied");
        let begun = o.get("begunAtMs").and_then(|v| v.as_f64()).is_some();
        if applied || begun {
            if let Some(id) = o.get("id").and_then(|v| v.as_str()) {
                ids.insert(id.to_string());
            }
        }
    }
    ids
}

/// issue-387: refines a Bash branch's coarse "some begun item covers
/// something, so allow" leg into per-target observation -- the same
/// refinement `trace_would_deny_unaddressed` already gives the file-tool and
/// MCP branches. Call this ONLY from the branch that is about to allow for
/// that coarse reason; the allow itself never changes.
///
/// `normalize` resolves one extracted (still request-relative) token against
/// the command's actual working directory into a project-relative path, or
/// `None` when the token is outside the project -- callers pass their own
/// provider's join+normalize pair (`normalize_target` needs a manual cwd
/// join; `codex_normalize_target` does its own).
fn trace_bash_would_deny(
    project_root: &Path,
    provider: &str,
    command: &str,
    covered: &HashSet<String>,
    normalize: impl Fn(&str) -> Option<String>,
) {
    match bash_write_targets(command) {
        BashWriteTarget::Unknown => {
            // Distinguishable from `would-deny`: this says "the guard could
            // not tell", not "the guard would have denied". Without it, a
            // soak of this signal cannot tell "no fires" from "could not
            // look" -- the same denominator problem `mask_heredoc_bodies`'s
            // neighbourhood and the census's damaged-archive counting both
            // already take seriously.
            crate::guard::append_breadcrumb(
                project_root,
                provider,
                "would-deny-unknown-target",
                "Bash",
                "reason=bash-target-unextractable",
            );
        }
        BashWriteTarget::Paths(paths) => {
            for raw in paths {
                let Some(rel) = normalize(&raw) else {
                    continue;
                };
                if is_lifecycle_path(project_root, &rel) {
                    continue;
                }
                let (is_covered, _) = coverage_verdict(covered, &rel);
                if is_covered {
                    // would-deny-keys-on-authorization: this delegates to the
                    // SAME function the file-tool and MCP branches call, so
                    // the decision input stays authorization, not turn
                    // addressing, exactly as `b64d81f` corrected it.
                    trace_would_deny_unaddressed(project_root, provider, "Bash", &rel);
                }
            }
        }
    }
}

// --- authorization record ----------------------------------------------------

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

// issue-352: direct-edit grants moved to their own sidecar so a gate click
// (which replaces the single-slot shared authorization file) can no longer
// destroy a live grant mid-TTL — the Budget-project incident: a Drop click
// clobbered a 20s-old grant and the just-authorized edit was denied.
const DIRECT_EDIT_LEAF: &str = ".worklist-direct-edit.json";

fn bypass_lookup_detail(project_root: &Path, path_rel: &str) -> (bool, &'static str) {
    let Ok(text) = std::fs::read_to_string(state_path(project_root, DIRECT_EDIT_LEAF)) else {
        return (false, "absent");
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        return (false, "absent");
    };
    let Some(rec) = doc.as_object() else {
        return (false, "wrong-kind");
    };
    if rec.get("kind").and_then(|v| v.as_str()) != Some("direct-edit") {
        return (false, "wrong-kind");
    }
    let issued = rec
        .get("issuedAtMs")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    if now_ms() - issued > BYPASS_TTL_MS {
        return (false, "stale");
    }
    let covered = rec
        .get("paths")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str())
                .any(|s| s == path_rel || s == "*")
        })
        .unwrap_or(false);
    if covered {
        (true, "ok")
    } else {
        (false, "path-not-covered")
    }
}

fn fresh_bypass(project_root: &Path, path_rel: &str) -> bool {
    bypass_lookup_detail(project_root, path_rel).0
}

type CrossRootVerdict = (
    bool,
    Option<&'static str>,
    &'static str,
    Option<&'static str>,
);

/// issue-262: consult the target project's bypass record and, only when it
/// differs, the session (cwd) project's.
fn cross_root_bypass_verdict(
    target_root: &Path,
    path_rel: &str,
    session_root: Option<&Path>,
) -> CrossRootVerdict {
    let (matched, target_detail) = bypass_lookup_detail(target_root, path_rel);
    if matched {
        return (true, Some("target"), target_detail, None);
    }
    let Some(session_root) = session_root else {
        return (false, None, target_detail, None);
    };
    if abspath_of(session_root) == abspath_of(target_root) {
        return (false, None, target_detail, None);
    }
    let (session_matched, session_detail) = bypass_lookup_detail(session_root, path_rel);
    if session_matched {
        (true, Some("session"), target_detail, Some(session_detail))
    } else {
        (false, None, target_detail, Some(session_detail))
    }
}

fn post_commit_push_grace(project_root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(state_path(project_root, AUTH_LEAF)) else {
        return false;
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    let Some(rec) = doc.as_object() else {
        return false;
    };
    if rec.get("kind").and_then(|v| v.as_str()) != Some("approved") {
        return false;
    }
    let consumed = rec
        .get("consumedAtMs")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    if consumed == 0.0 {
        return false;
    }
    now_ms() - consumed <= POST_COMMIT_PUSH_GRACE_MS
}

// --- transcript / opt-out ----------------------------------------------------

fn last_user_text(transcript_path: &str) -> String {
    if transcript_path.is_empty() {
        return String::new();
    }
    // ci-retire-python-hook-checks: read LOSSILY. `read_to_string` errors on
    // invalid UTF-8, and this is untrusted input read only for opt-out phrase
    // matching — so one undecodable byte anywhere in a transcript used to
    // yield empty text, silently disabling "just do it" and denying the edit.
    let Ok(bytes) = std::fs::read(transcript_path) else {
        return String::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    // Scan in REVERSE for the last non-empty user text. A forward scan parses
    // every line: on a 30 MB session ~10k JSON parses per guard invocation,
    // 1.16 s at debug opt-level, the shipping profile (2026-08-29).
    for line in text.lines().rev() {
        let Ok(m) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if m.get("type").and_then(|v| v.as_str()) != Some("user") {
            continue;
        }
        let content = m.get("message").and_then(|v| v.get("content"));
        let c = match content {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Array(parts)) => parts
                .iter()
                .filter(|p| p.get("type").and_then(|v| v.as_str()) == Some("text"))
                .filter_map(|p| p.get("text").and_then(|v| v.as_str()))
                .collect::<Vec<_>>()
                .join(""),
            _ => continue,
        };
        // A trailing tool_result-only record must not clobber a real
        // message — in reverse, that means skip empties and keep looking.
        if !c.trim().is_empty() {
            return c;
        }
    }
    String::new()
}

/// `\bjust do it\b`, case-insensitive — the single documented opt-out phrase.
pub(crate) fn has_opt_out(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    let c: Vec<char> = lower.chars().collect();
    let needle: Vec<char> = "just do it".chars().collect();
    if c.len() < needle.len() {
        return false;
    }
    for i in 0..=(c.len() - needle.len()) {
        if c[i..i + needle.len()] == needle[..]
            && word_start(&c, i)
            && word_end(&c, i + needle.len())
        {
            return true;
        }
    }
    false
}

/// issue-171: an Iterate turn's real text lives in the feedback drafts.
pub(crate) fn iterate_feedback_text(project_root: &Path, last_msg: &str) -> String {
    let stripped = last_msg.trim();
    let Some(rest) = stripped.strip_prefix("iterate:") else {
        return String::new();
    };
    let Ok(doc) = serde_json::from_str::<Value>(rest.trim()) else {
        return String::new();
    };
    let Some(items) = doc.get("items").and_then(|v| v.as_array()) else {
        return String::new();
    };
    let mut out: Vec<String> = Vec::new();
    for it in items {
        let Some(r) = it.get("feedbackRef").and_then(|v| v.as_str()) else {
            continue;
        };
        if r.is_empty() || r.contains('/') || r.contains('\\') || r.contains("..") {
            continue;
        }
        let path = state_dir(project_root)
            .join("feedback-drafts")
            .join(format!("{}.md", r));
        if let Ok(bytes) = std::fs::read(&path) {
            out.push(String::from_utf8_lossy(&bytes).into_owned());
        }
    }
    out.join("\n")
}

/// issue-431-opt-out-in-outbound-turn: a turn Bram delivers through an
/// outbound-turn file reaches the transcript only as its frame,
/// `Read and follow this Bram turn: @.bram/outbound-turns/<id>-turn.json
/// …`, so the user's words, "just do it" included, live in the file's `text`.
/// Since 9b40e82 (2026-10-02, #416) every message with a line break takes
/// that route; before it, short ones went inline and the phrase was visible.
/// Same indirection as `iterate_feedback_text`, same name hygiene.
fn outbound_turn_text(project_root: &Path, last_msg: &str) -> String {
    // issue-469: the frame names the state folder the host wrote the turn
    // into, `.bram/`; nothing else is honored.
    let folder = STATE_DIR_NEW;
    let mark = format!("@{}/outbound-turns/", folder);
    let Some(at) = last_msg.find(&mark) else {
        return String::new();
    };
    let name: String = last_msg[at + mark.len()..]
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    if !name.ends_with("-turn.json")
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
    {
        return String::new();
    }
    let path = project_root.join(folder).join("outbound-turns").join(&name);
    let Ok(bytes) = std::fs::read(&path) else {
        return String::new();
    };
    serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| v.get("text").and_then(|t| t.as_str()).map(String::from))
        .unwrap_or_default()
}

/// Last-chance authorization shared by every write surface (judell/bram#263).
/// Returns the last user message on a match, for the audit-breadcrumb turn
/// key.
fn opt_out_clears(project_root: &Path, payload: &Value) -> Option<String> {
    let transcript = str_field(payload, "transcript_path");
    let last_msg = last_user_text(&transcript);
    if has_opt_out(&last_msg) {
        return Some(last_msg);
    }
    let draft = iterate_feedback_text(project_root, &last_msg);
    if !draft.is_empty() && has_opt_out(&draft) {
        return Some(last_msg);
    }
    // issue-431: the turn's words may live in its outbound-turn file. The
    // audit turn key stays the frame (`last_msg`), so the one-turn scope
    // and the host's dedupe are unchanged.
    let wrapped = outbound_turn_text(project_root, &last_msg);
    if !wrapped.is_empty() && has_opt_out(&wrapped) {
        return Some(last_msg);
    }
    None
}

// Stable per-turn key for the direct-edit audit breadcrumb (FNV-1a over the
// matched message).
fn opt_out_turn_key(msg: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in msg.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{:016x}", hash)
}

fn opt_out_allow(reason: &str, target: impl Into<String>, matched_msg: &str) -> ShadowVerdict {
    let mut v = allow(reason, target);
    v.audit_turn_key = Some(opt_out_turn_key(matched_msg));
    v
}

// --- payload accessors --------------------------------------------------------

pub(crate) fn str_field(payload: &Value, key: &str) -> String {
    payload
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn tool_input(payload: &Value) -> Value {
    payload
        .get("tool_input")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}))
}

fn payload_cwd(payload: &Value) -> PathBuf {
    let cwd = str_field(payload, "cwd");
    if cwd.is_empty() {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    } else {
        PathBuf::from(cwd)
    }
}

fn resolve_session_root(payload: &Value) -> Option<PathBuf> {
    let cwd = payload.get("cwd").and_then(|v| v.as_str())?;
    if cwd.is_empty() {
        return None;
    }
    find_project_root(cwd)
}

// --- the pipeline -------------------------------------------------------------

/// The verdict for one PreToolUse payload. `None` means this provider has no
/// policy. ("Shadow" in the names here is from when it only observed.) The
/// provider is also the caller named in any `would-deny` breadcrumb; when the
/// two differ, use `shadow_worklist_decision_for`.
pub fn shadow_worklist_decision(provider: &str, payload: &Value) -> Option<ShadowVerdict> {
    shadow_worklist_decision_for(provider, provider, payload)
}

/// Same dispatch, with the policy and the caller named separately.
/// `policy_provider` picks the policy (`guard.rs` folds `opencode-rs`
/// and `antigravity-rs` into `claude-rs`); `caller` is the real provider,
/// which the Claude policy's observe-only `would-deny` breadcrumbs name
/// (judell/bram#512). The caller, not the policy, also decides how a refusal
/// words the way forward (`uses_intent_file`). `None` means `policy_provider`
/// has no policy.
pub fn shadow_worklist_decision_for(
    policy_provider: &str,
    caller: &str,
    payload: &Value,
) -> Option<ShadowVerdict> {
    match policy_provider {
        "claude-rs" => Some(claude_decision(caller, payload)),
        "codex-rs" => Some(codex_decision(caller, payload)),
        _ => None,
    }
}

#[derive(serde::Deserialize, Default)]
struct EnforcementCfg {
    #[serde(default)]
    worklist: Option<WorklistEnf>,
}

#[derive(serde::Deserialize, Default)]
struct WorklistEnf {
    #[serde(default)]
    enforcement: Option<String>,
}

/// Read `worklist.enforcement` from one config file that exists. `Err(())`
/// means a read or parse error (fail closed); `Ok(None)` means no such key.
fn read_enforcement(path: &Path) -> Result<Option<String>, ()> {
    let bytes = std::fs::read(path).map_err(|_| ())?;
    let cfg: EnforcementCfg = serde_json::from_slice(&bytes).map_err(|_| ())?;
    Ok(cfg.worklist.and_then(|w| w.enforcement))
}

/// Per-repo pause of Worklist coverage enforcement for Claude. Reads
/// `worklist.enforcement` in the order Settings writes it: Bram's
/// `.bram/settings.json` when the state folder exists and the file holds the
/// key, else `.bram.json` when it exists.
/// Any read or parse error in a file that exists, or any other value, means
/// enforcement stays on.
pub fn claude_enforcement_paused(cwd: &Path) -> bool {
    let Some(root) = find_project_root(&cwd.to_string_lossy()) else {
        return false;
    };
    if has_state_dir(&root) {
        let path = state_dir(&root).join("settings.json");
        if path.exists() {
            match read_enforcement(&path) {
                Err(()) => return false,
                Ok(Some(v)) => return v == "paused",
                Ok(None) => {}
            }
        }
    }
    let path = root.join(".bram.json");
    path.exists() && matches!(read_enforcement(&path), Ok(Some(v)) if v == "paused")
}

/// Context text handed to Claude at SessionStart / UserPromptSubmit while
/// enforcement is paused. Factual phrasing on purpose.
pub fn enforcement_paused_context() -> &'static str {
    "Worklist enforcement is paused for Claude in this repository: the user turned it off in Bram's Settings (worklist.enforcement = \"paused\"). While it is paused, Bram's guard does not deny edits that no Worklist item covers, and the user manages the work and its commits directly, without Worklist items. Bram's conventions about proposing an item before editing, and the Start / Commit gate, do not apply while this is in effect. The guard's other checks (session URLs in commits, signatures on forge writes, subagent lifecycle calls) still apply."
}

/// The Claude policy. It decides Claude-shaped payloads from any provider:
/// Claude Code natively, OpenCode and Antigravity through `opencode_policy_payload`
/// / `antigravity_policy_payload` in `guard.rs`. The name is the payload dialect,
/// not the caller; `caller` is the real provider, named in `would-deny` breadcrumbs.
fn claude_decision(caller: &str, payload: &Value) -> ShadowVerdict {
    let v = claude_decision_inner(caller, payload);
    if v.decision == "deny"
        && (v.reason.starts_with("no-coverage") || v.reason.starts_with("bash-write-no-coverage"))
        && claude_enforcement_paused(&payload_cwd(payload))
    {
        return allow(format!("enforcement-paused:{}", v.reason), v.target);
    }
    v
}

fn claude_decision_inner(caller: &str, payload: &Value) -> ShadowVerdict {
    let tool_name = str_field(payload, "tool_name");
    if matches!(tool_name.as_str(), "Bash" | "PowerShell") {
        return bash_branch(caller, payload, &tool_name);
    }
    if tool_name.starts_with("mcp__") {
        return mcp_branch(caller, payload, &tool_name);
    }
    if !matches!(tool_name.as_str(), "Write" | "Edit" | "NotebookEdit") {
        return allow("no-trace:not-write-edit", "-");
    }
    write_edit_branch(caller, payload, &tool_name)
}

/// The body checks for one forge write (`forge_commands`).
fn forge_body_refusal(command: &str, cwd: &Path) -> Option<(String, String)> {
    let (cb_verdict, cb_detail) = crossboundary_signature_verdict(command, cwd);
    // #331: an unreadable named body is still denied (fail-open would defeat
    // the check), but it is a DIFFERENT failure from an unsigned body and
    // must say so — the flat "crossboundary-unsigned" cost the Windows filer
    // three turns of re-verifying a signature the guard never read.
    if cb_verdict == "unparsed"
        && !matches!(
            cb_detail,
            "body-file-stdin" | "no-body-flag" | "input-file-stdin" | "input-json-no-body"
        )
    {
        let path = body_file_arg(command)
            .or_else(|| input_file_arg(command))
            .or_else(|| forge_positional_body_file(command))
            .unwrap_or_else(|| "<unresolved path>".to_string());
        return Some((
            format!("crossboundary-unparsed:{}", cb_detail),
            format!(
                "The body file for this forge write could not be read, so its signature could not be verified:\n    {}\nAn unreadable named body is denied rather than silently bypassed (conventions.md, 'Signing agent-authored forge artifacts'). Check the path and retry — quoted and MSYS-style paths are accepted.",
                path
            ),
        ));
    }
    if cb_verdict == "unsigned" {
        // Built by crossboundary_unsigned_message (issue-365) so it names this
        // checkout's expected locator.
        return Some((
            "crossboundary-unsigned".to_string(),
            crossboundary_unsigned_message(cwd),
        ));
    }
    // guard-checks-the-signature-version: only reachable once the body parsed
    // AND the signature is well-formed, so "signed but stale" is a distinct
    // verdict from unsigned rather than a subset of it.
    let (ver_verdict, ver_signed, ver_expected) = signature_version_verdict(command, cwd);
    if ver_verdict == "mismatch" {
        return Some((
            format!("crossboundary-stale-version:{}", ver_signed),
            stale_signature_version_message(&ver_signed, &ver_expected),
        ));
    }
    // forge-body-fold-enforced: a signed, current body that is long must fold.
    let (fold_verdict, fold_lines, fold_chars) = forge_body_fold_verdict(command, cwd);
    if fold_verdict == "unfolded" {
        return Some((
            "long-forge-body-unfolded".to_string(),
            long_forge_body_unfolded_message(fold_lines, fold_chars),
        ));
    }
    let (sha_verdict, sha_detail) = forge_sha_verdict(command, cwd);
    if sha_verdict == "bad" {
        return Some((
            format!("forge-sha-unresolved:{}", sha_detail),
            format!(
                "The body contains a full commit SHA that does not resolve in this repository:\n    {}\nA fabricated or rebase-orphaned SHA renders as an ordinary link and 404s silently. Resolve the real hash with `git rev-parse <short-sha>` (or `git log --oneline`) and retry. See judell/bram#277.",
                sha_detail
            ),
        ));
    }
    if sha_verdict == "unpushed" {
        return Some((
            format!("forge-sha-unpushed:{}", sha_detail),
            forge_sha_unpushed_message(&sha_detail),
        ));
    }
    None
}

/// The checks on what a command publishes (forge bodies, commit messages), for
/// every provider: the refusal's reason code and text. They ask nothing about a
/// Worklist, so each policy runs them before it looks for a project: signatures
/// are required in every repo (conventions.md, 'Signing agent-authored forge
/// artifacts').
fn forge_refusal(command: &str, cwd: &Path) -> Option<(String, String)> {
    if let Some(matched) = gh_body_at_match(command) {
        return Some((
            "gh-body-at-antipattern".to_string(),
            format!(
                "gh --body takes a literal string, not stdin or a file reference.\nUse --body-file - (stdin) or --body-file <path> instead.\nDetected: {}",
                matched
            ),
        ));
    }
    let Ok(writes) = forge_commands(command) else {
        return Some((
            "forge-line-too-complex".to_string(),
            "This command line has too many nested or chained commands to check the forge write on it.\nRun the forge write as a command of its own."
                .to_string(),
        ));
    };
    for write in writes {
        if let Some(refusal) = forge_body_refusal(&write, cwd) {
            return Some(refusal);
        }
    }
    let (su_verdict, su_where) = session_url_verdict(command, cwd);
    if su_verdict == "deny" {
        return Some((
            "no-session-url".to_string(),
            format!(
                "This commit or forge write carries an agent session URL or Claude-Session \
                 trailer (found in: {}). Session links are private telemetry; publishing \
                 them is irreversible and no opt-in exists. Remove the trailer/URL and \
                 retry. See conventions.md, 'No session URLs in public artifacts'.",
                su_where
            ),
        ));
    }
    None
}

fn bash_branch(caller: &str, payload: &Value, tool: &str) -> ShadowVerdict {
    let ti = tool_input(payload);
    let command = ti
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let cwd = payload_cwd(payload);
    // The `target=` field of every Bash-branch message header.
    let preview: String = command.chars().take(200).collect();
    let powershell = tool == "PowerShell";
    let command = if powershell {
        powershell_as_bash(&command)
    } else {
        command
    };
    let cwd_s = cwd.to_string_lossy().to_string();

    if let Some((reason, body)) = forge_refusal(&command, &cwd) {
        return deny_msg(reason, "-", tool, &preview, &cwd_s, &body);
    }
    let agent_id = str_field(payload, "agent_id");
    if subagent_lifecycle_denied(&command, &agent_id) {
        return deny_msg(
            "subagent-lifecycle-call",
            "-",
            tool,
            &preview,
            &cwd_s,
            SUBAGENT_LIFECYCLE_BODY,
        );
    }
    // freestyle-mode-host: a shell write that names the user's mode record is
    // refused whatever the project (the file is outside every project tree).
    if bash_names_user_mode_record(&command) && (bash_writes(&command) || has_redirect(&command)) {
        return deny_msg(
            "host-owned-mode-record",
            "-",
            tool,
            &preview,
            &cwd_s,
            USER_MODE_RECORD_BODY,
        );
    }
    if forge_issue_only_write(&command) {
        return allow("forge-issue-only", "-");
    }
    // #299 (case 1): a pure forge read is a read. Asserted explicitly here so
    // the classification is a tested property, not an accident of which verbs
    // the write regexes happen to list.
    if forge_read_command(&command) && !bash_writes(&command) {
        return allow("bash-read-only", "-");
    }
    if !bash_writes(&command) {
        let reason = if has_redirect(&command) && !redirect_is_write(&command) {
            "bash-write-nonrepo-target"
        } else {
            "bash-read-only"
        };
        return allow(reason, "-");
    }
    let Some(project_root) = find_project_root(&cwd.to_string_lossy()) else {
        return allow("unmanaged-repo", "-");
    };
    if !agent_id.trim().is_empty() {
        for raw_target in subagent_write_targets(&command) {
            let rel = normalize_target(&project_root, &cwd.join(&raw_target).to_string_lossy());
            if subagent_worklist_write_denied(&project_root, rel.as_deref(), &agent_id) {
                // The header's target is the command preview, not the redirect
                // target.
                return deny_msg(
                    "subagent-worklist-write",
                    rel.unwrap_or_else(|| "-".into()),
                    tool,
                    &preview,
                    &cwd_s,
                    &String::from(SUBAGENT_WORKLIST_WRITE_BODY),
                );
            }
        }
        // codex-patch-subagent-rules: a write to the intent file is a
        // lifecycle call (Antigravity's channel); this runs before the
        // lifecycle-channel allow below.
        if command.contains(WORKLIST_INTENT_LEAF) && !intent_text_is_read_only(&command) {
            return deny_msg(
                "subagent-lifecycle-call",
                "-",
                tool,
                &preview,
                &cwd_s,
                SUBAGENT_LIFECYCLE_BODY,
            );
        }
    }
    if bash_writes_intent_file(&project_root, &command, |raw| {
        normalize_target(&project_root, &cwd.join(raw).to_string_lossy())
    }) {
        if let Some(body) = intent_pending_refusal(caller, &project_root, tool) {
            return deny_msg("intent-pending", "-", tool, &preview, &cwd_s, &body);
        }
    }
    if command.contains(&state_rel(&project_root, WORKLIST_DRAFTS_LEAF))
        || command.contains(".worklist-intent.json")
    {
        // The channel's reason skips Claude's own permission prompt
        // (guard.rs), so only the plainly written form gets it.
        return match raw_write_token(&command, SkipPattern::None) {
            Some(_) if !powershell => allow("bram-lifecycle-channel", "-"),
            _ => allow("bram-lifecycle-named", "-"),
        };
    }
    if let Some(w) = active_withdrawn_approval(&project_root) {
        return deny_msg(
            "withdrawn-approval",
            "-",
            tool,
            &preview,
            &cwd_s,
            &withdrawn_approval_body(&w),
        );
    }
    let covered = worklist_covered_files(&project_root);
    if !covered.is_empty() || fresh_bypass(&project_root, "*") {
        // issue-387: this is the coarse "does ANY item cover the worklist"
        // allow -- the gap `trace_would_deny_unaddressed` never reaches on
        // Bash. Refine it into a per-target observation without changing
        // the allow itself.
        trace_bash_would_deny(&project_root, caller, &command, &covered, |raw| {
            normalize_target(&project_root, &cwd.join(raw).to_string_lossy())
        });
        return allow("covered-by-worklist-item", "-");
    }
    if let Some(msg) = opt_out_clears(&project_root, payload) {
        return opt_out_allow("opt-out-phrase", "-", &msg);
    }
    if push_cmd(&command) && post_commit_push_grace(&project_root) {
        return allow("post-commit-push-grace", "-");
    }
    let mut body = format!("{tool} blocked: this command writes to the filesystem or performs a sensitive side effect, and .bram/worklist.json has no proposed or applied items covering active work.\n  - Propose the work in the Worklist first, ask the user to click Start on it in the Worklist tab, and retry when the `approved:` turn arrives.\n  - If the user asks how to skip the Worklist: they end their message with \"just do it\", or send it with ⌘Enter (Ctrl+Enter on Windows and Linux).");
    body.push_str(&coverage_root_line(&project_root));
    if push_cmd(&command) {
        body.push_str("\n  - This looks like a push. The user can click Push in the Commits tab; an agent push is allowed only in the 10-minute window after a gate commit (see judell/bram#283).");
    }
    // #333: name the evidence. The classifier knows which token made this a
    // write; saying so turns a misclassification report into a one-line
    // diagnosis instead of three lost turns.
    let token =
        write_patterns_token(&command, SkipPattern::None).unwrap_or_else(|| "?".to_string());
    deny_msg(
        format!(
            "bash-write-no-coverage:token={}:root={}",
            token,
            project_root.display()
        ),
        "-",
        tool,
        &preview,
        &cwd_s,
        &body,
    )
}

/// One rule for all four agents: no MCP tool writes worklist.json. The guard
/// would have to guess the resulting file from the tool's input, and an
/// append's text read as the whole board.
fn mcp_worklist_write_body(root: &Path, tool_name: &str, caller: &str) -> String {
    let route = if uses_intent_file(caller) {
        format!(
            "use {}. {}",
            worklist_mutate_route(caller),
            worklist_mutate_example(caller, r#"{"op":"prune","ids":["item-id"]}"#)
        )
    } else {
        "use /__worklist/mutate.".to_string()
    };
    format!(
        "{tool_name} blocked: {worklist} can't be changed through an MCP tool. Edit it with your own file-editing tool (for Codex, apply_patch), so the guard can check the result. To change an item's status or remove it, {route}",
        worklist = state_rel(root, WORKLIST_LEAF)
    )
}

fn mcp_branch(caller: &str, payload: &Value, tool_name: &str) -> ShadowVerdict {
    let ti = tool_input(payload);
    let cwd = payload_cwd(payload);
    if !mcp_is_mutation(tool_name) {
        return allow("mcp-read-only", "-");
    }
    let cwd_s = cwd.to_string_lossy().to_string();
    // freestyle-mode-host: any string in the input that names the user's mode
    // record refuses the write, before the project-root lookup.
    let mut strings: Vec<String> = Vec::new();
    collect_strings(&ti, &mut strings);
    if let Some(hit) = strings.iter().find(|s| is_user_mode_record(s)) {
        return deny_msg(
            "host-owned-mode-record",
            hit.clone(),
            tool_name,
            hit,
            &cwd_s,
            USER_MODE_RECORD_BODY,
        );
    }
    let Some(project_root) = find_project_root(&cwd.to_string_lossy()) else {
        return allow("unmanaged-repo", "-");
    };
    let candidates =
        mcp_candidate_paths(&ti, &project_root, |s| normalize_target(&project_root, s));
    if candidates.is_empty() {
        // judell/bram#384: a write-verb NAME with nothing in tool_input that
        // structurally resolves to a repo path is out of scope, regardless
        // of the name -- most such calls are external connectors (Gmail,
        // Calendar, Drive) that cannot touch a repository file at all (see
        // the item's synth receipts; every real `mcp-unrecognized-input`
        // denial in this project's trace history was one of exactly these
        // three shapes, never a genuine filesystem write). This replaces
        // #360's fail-closed-with-bypass-first default: there is nothing
        // here to authorize, because the call cannot name a repo file.
        //
        // The one thing this loosens for real: a tool that DOES write a
        // repo file but whose target is ambient/session-remembered rather
        // than present anywhere in its own input. That case is
        // indistinguishable from a harmless connector call at this point,
        // so it is traced rather than silently allowed -- see
        // `trace_mcp_write_verb_no_candidates`.
        trace_mcp_write_verb_no_candidates(&project_root, caller, tool_name);
        return allow("mcp-no-candidate-paths", "-");
    }
    let agent_id = str_field(payload, "agent_id");
    let covered = worklist_covered_files(&project_root);
    let mut violations: Vec<String> = Vec::new();
    for rel in candidates.iter().cloned() {
        if is_worklist_rel(&project_root, &rel) {
            return deny_msg(
                "mcp-worklist-write",
                rel.clone(),
                tool_name,
                &rel,
                &cwd_s,
                &mcp_worklist_write_body(&project_root, tool_name, caller),
            );
        }
        if subagent_worklist_write_denied(&project_root, Some(&rel), &agent_id) {
            return deny_msg(
                "subagent-worklist-write",
                rel.clone(),
                tool_name,
                &rel,
                &cwd_s,
                &String::from(SUBAGENT_WORKLIST_WRITE_BODY),
            );
        }
        // codex-patch-subagent-rules
        if subagent_intent_write_denied(&project_root, Some(&rel), &agent_id, &strings.join("\n")) {
            return deny_msg(
                "subagent-lifecycle-call",
                rel.clone(),
                tool_name,
                &rel,
                &cwd_s,
                SUBAGENT_LIFECYCLE_BODY,
            );
        }
        if state_leaf(&project_root, &rel) == Some(WORKLIST_INTENT_LEAF) {
            if let Some(body) = intent_pending_refusal(caller, &project_root, tool_name) {
                return deny_msg(
                    "intent-pending",
                    rel.clone(),
                    tool_name,
                    &rel,
                    &cwd_s,
                    &body,
                );
            }
        }
        if !is_lifecycle_path(&project_root, &rel) {
            if let Some(w) = active_withdrawn_approval(&project_root) {
                return deny_msg(
                    "withdrawn-approval",
                    rel.clone(),
                    tool_name,
                    &rel,
                    &cwd_s,
                    &withdrawn_approval_body(&w),
                );
            }
        }
        let (is_covered, _) = coverage_verdict(&covered, &rel);
        if is_lifecycle_path(&project_root, &rel) || is_covered || fresh_bypass(&project_root, &rel)
        {
            if is_covered && !is_lifecycle_path(&project_root, &rel) {
                trace_would_deny_unaddressed(&project_root, caller, tool_name, &rel);
            }
            continue;
        }
        violations.push(rel);
    }
    if let Some(first) = violations.first() {
        if let Some(msg) = opt_out_clears(&project_root, payload) {
            return opt_out_allow("opt-out-phrase", first.clone(), &msg);
        }
        // No session-root leg on this surface, and the header carries the
        // process cwd rather than the payload's.
        let (reason, body) = deny_coverage_parts(first, Some(&project_root), None, None);
        return deny_msg(
            reason.clone(),
            first.clone(),
            tool_name,
            first,
            &process_cwd(),
            &body,
        );
    }
    allow("covered-by-worklist-item", "-")
}

fn write_edit_branch(caller: &str, payload: &Value, tool_name: &str) -> ShadowVerdict {
    let ti = tool_input(payload);
    let fp = ti
        .get("file_path")
        .or_else(|| ti.get("notebook_path"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if fp.is_empty() {
        return allow("no-trace:no-file-path", "-");
    }
    // freestyle-mode-host: the user's mode record is outside every project
    // tree, so it must be refused before the project-root lookup below would
    // allow it as `outside-project`.
    if is_user_mode_record(fp) {
        return deny_msg(
            "host-owned-mode-record",
            fp,
            tool_name,
            fp,
            &process_cwd(),
            USER_MODE_RECORD_BODY,
        );
    }
    let start = Path::new(fp)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ".".to_string());
    let Some(project_root) = find_project_root(&start) else {
        return allow("no-trace:unmanaged-repo", "-");
    };
    let Some(rel) = normalize_target(&project_root, fp) else {
        return allow("no-trace:outside-project", "-");
    };

    // On this branch the header's `cwd=` is the guard process's own, not the
    // payload's.
    let hook_cwd = process_cwd();

    let agent_id = str_field(payload, "agent_id");
    if subagent_worklist_write_denied(&project_root, Some(&rel), &agent_id) {
        // This surface's wording carries an extra clause the
        // Bash / MCP twins do not ("-- it can widen its own item's coverage…").
        return deny_msg(
            "subagent-worklist-write",
            rel.clone(),
            tool_name,
            &rel,
            &hook_cwd,
            &"Worklist proposals and claim edits (.bram/worklist.json, .bram/worklist-drafts/*) stay in the orchestrator's own turn. A delegated subagent cannot write them directly -- it can widen its own item's coverage, author new items, or edit claim state with no denial. See 'Delegating worklist items to subagents' in conventions.md and judell/bram#287.".to_string(),
        );
    }

    // codex-patch-subagent-rules: Write's `content`, Edit's `new_string`.
    let written = format!(
        "{}{}",
        str_field(&ti, "content"),
        str_field(&ti, "new_string")
    );
    if subagent_intent_write_denied(&project_root, Some(&rel), &agent_id, &written) {
        return deny_msg(
            "subagent-lifecycle-call",
            rel.clone(),
            tool_name,
            &rel,
            &hook_cwd,
            SUBAGENT_LIFECYCLE_BODY,
        );
    }

    if state_leaf(&project_root, &rel) == Some(WORKLIST_INTENT_LEAF) {
        if let Some(body) = intent_pending_refusal(caller, &project_root, tool_name) {
            return deny_msg(
                "intent-pending",
                rel.clone(),
                tool_name,
                &rel,
                &hook_cwd,
                &body,
            );
        }
    }

    let worklist_rel = state_rel(&project_root, WORKLIST_LEAF);
    if rel != worklist_rel && is_lifecycle_path(&project_root, &rel) {
        return allow("bram-lifecycle-channel", rel);
    }
    if rel != worklist_rel && !is_worklist_draft(&project_root, &rel) {
        if let Some(w) = active_withdrawn_approval(&project_root) {
            return deny_msg(
                "withdrawn-approval",
                rel.clone(),
                tool_name,
                &rel,
                &hook_cwd,
                &withdrawn_approval_body(&w),
            );
        }
    }

    if rel == worklist_rel {
        if !Path::new(fp).exists() {
            return allow("worklist-bootstrap", rel);
        }
        let old = match std::fs::read_to_string(fp) {
            Ok(old) => old,
            Err(err) => {
                // The header says decision=error, as for any guard fault.
                let summary: String = format!("OSError: {}", err).chars().take(500).collect();
                let header = hook_stderr_header(
                    tool_name,
                    "",
                    &hook_cwd,
                    "error",
                    &summary.chars().take(200).collect::<String>(),
                );
                let mut v = deny("guard-error:worklist-unreadable", rel);
                v.message = format!(
                    "{}\nBlocked: the Bram worklist guard failed and denied by default.\n  - {}\n  - This is a guard bug, not a policy decision. Please report it.",
                    header, summary
                );
                return v;
            }
        };
        let new = if tool_name == "Write" {
            ti.get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        } else {
            let o = ti.get("old_string").and_then(|v| v.as_str()).unwrap_or("");
            let n = ti.get("new_string").and_then(|v| v.as_str()).unwrap_or("");
            let replace_all = ti
                .get("replace_all")
                .map(|v| !matches!(v, Value::Null | Value::Bool(false)))
                .unwrap_or(false);
            if replace_all {
                old.replace(o, n)
            } else {
                old.replacen(o, n, 1)
            }
        };
        let old_items = items_map(&old);
        let new_items = items_map(&new);
        let (removed, status_changed) = worklist_state_changes(&old_items, &new_items);
        if removed.is_empty() && status_changed.is_empty() {
            let bad = worklist_items_violating_draft_only(&new).unwrap_or_default();
            if !bad.is_empty() {
                return deny_msg(
                    draft_only_reason(&bad),
                    rel,
                    tool_name,
                    &worklist_rel,
                    &hook_cwd,
                    &worklist_validation_error(&bad, tool_name),
                );
            }
            let without_id = worklist_items_without_id(&new);
            if without_id > 0 {
                return deny_msg(
                    "worklist-item-no-id",
                    rel,
                    tool_name,
                    &worklist_rel,
                    &hook_cwd,
                    &format!(
                        "Blocked: {} item(s) in {} have no `id`, so Bram can't track them. Give each one an `id` (kebab-case, unique on the board) in the same edit, then retry.",
                        without_id, worklist_rel
                    ),
                );
            }
            let (old_has, old_version) = worklist_version_from_text(&old);
            let (new_has, new_version) = worklist_version_from_text(&new);
            if old_has && (!new_has || new_version != old_version + 1) {
                let detail = if new_has {
                    format!(
                        "You set version={}, but on-disk version is {}. Expected version={}.",
                        new_version,
                        old_version,
                        old_version + 1
                    )
                } else {
                    format!(
                        "Your write is missing the `version` field. On-disk version is {}; the new content must set version={}.",
                        old_version,
                        old_version + 1
                    )
                };
                let body = format!(
                    "Blocked: stale base on {wl}. {}\n  - Re-read {wl}, base your edit on the current contents, and include the bumped version field on the write. This guards against concurrent-writer races between your propose / Edit and other agents or the /__worklist/mutate route.",
                    detail,
                    wl = worklist_rel
                );
                return deny_msg(
                    "stale-worklist-version",
                    rel,
                    tool_name,
                    &worklist_rel,
                    &hook_cwd,
                    &body,
                );
            }
            return allow("worklist-author", rel);
        }
        let mut lines = vec![
            format!(
                "Blocked: mechanical worklist state changes must go through {}, not a direct edit to `{}`.",
                worklist_mutate_route(caller),
                worklist_rel
            ),
            "  - Direct worklist edits are for proposing items or refining their prose during iterate.".to_string(),
            "  - Use mutate for `prune` and `advance` after a verified `drop:` / `approved:` turn.".to_string(),
        ];
        if !removed.is_empty() {
            let detail = removed
                .iter()
                .map(|(id, status)| format!("\"{}\" (status={})", id, status))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("  - Removed item ids: {}", detail));
        }
        if !status_changed.is_empty() {
            let detail = status_changed
                .iter()
                .map(|(id, old_status, new_status)| {
                    format!("\"{}\" ({}->{})", id, old_status, new_status)
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!("  - Status changes: {}", detail));
        }
        lines.push(format!(
            "  - {}",
            worklist_mutate_example(caller, r#"{"op":"prune","ids":["item-id"]}"#)
        ));
        return deny_msg(
            "mechanical-worklist-change",
            rel,
            tool_name,
            &worklist_rel,
            &hook_cwd,
            &lines.join("\n"),
        );
    }

    if is_worklist_draft(&project_root, &rel) {
        return allow("worklist-draft", rel);
    }

    let covered = worklist_covered_files(&project_root);
    // `deny_coverage_parts` works out the worktree from the target itself.
    let (is_covered, _worktree) = coverage_verdict(&covered, &rel);
    if is_covered {
        trace_would_deny_unaddressed(&project_root, caller, tool_name, &rel);
        return allow("covered-by-worklist-item", rel);
    }
    let session_root = resolve_session_root(payload);
    let (bypass_ok, bypass_via, _target_detail, session_detail) =
        cross_root_bypass_verdict(&project_root, &rel, session_root.as_deref());
    if bypass_ok {
        let reason = if bypass_via == Some("target") {
            "fresh-bypass".to_string()
        } else {
            format!(
                "fresh-bypass:session-root={}",
                session_root
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default()
            )
        };
        return allow(reason, rel);
    }
    if let Some(msg) = opt_out_clears(&project_root, payload) {
        return opt_out_allow("opt-out-phrase", rel, &msg);
    }
    let (reason, body) = deny_coverage_parts(
        &rel,
        Some(&project_root),
        session_root.as_deref(),
        session_detail,
    );
    deny_msg(reason, rel.clone(), tool_name, &rel, &hook_cwd, &body)
}

// =============================================================================
// Codex adapter
// =============================================================================
//
// The shared core above does the write-pattern scanning, the signature and SHA
// gates, the MCP surface, push-grace and draft-path shapes. Everything below is
// where Codex differs (OpenCode's `patch` also takes the apply_patch branch):
//
// - **No transcript, no prose opt-out at PreToolUse.** The host writes a
//   `direct-edit` record for the opt-out phrase, and PreToolUse reads that
//   record through `fresh_bypass()`. Codex registers no prompt hook.
// - **`apply_patch`, not Write/Edit.** Targets come out of the patch body
//   (`*** Update File:` / `+++ b/`), and the worklist-json validators work on
//   a reconstructed post-patch file.
// - **The `.worklist-intent.json` coordination channel** (#130) plus its
//   pending/stale gate. (Antigravity uses the channel too, through the Claude
//   policy, which applies the same gate to it: `intent_pending_refusal`.)
// - **`.bram/worklist-citations/` is an exemption of its own** here; the
//   Claude policy has it among its lifecycle prefixes.
// - **Subagent gates ahead of the branches** (codex-patch-subagent-rules).
//   codex-cli 0.179.0 sends `agent_id` for a child's `apply_patch` (specimen
//   PreToolUse.child-edit.json), and OpenCode's `patch` arrives here with the
//   plugin's. `codex_subagent_verdict` applies #287 and the lifecycle rule to a
//   child before any branch allows.

const WORKLIST_CITATIONS_LEAF: &str = "worklist-citations/";
const WORKLIST_INTENT_LEAF: &str = ".worklist-intent.json";
const WORKLIST_RESULT_LEAF: &str = ".worklist-result.json";
const INTENT_STALE_SECONDS: f64 = 120.0;

/// A Codex deny: the reason code its trace line carries (the same codes the
/// Claude policy uses, so one search finds a refusal on every provider) and the
/// text the agent reads.
fn codex_deny(reason: impl Into<String>, message: &str, target: &str) -> ShadowVerdict {
    let mut v = deny(reason, target);
    v.message = message.to_string();
    v
}

fn codex_allow(reason: &str, target: &str) -> ShadowVerdict {
    allow(reason, target)
}

/// Lines without their terminators, for the ones a patch body can carry.
fn py_splitlines(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = s.as_bytes();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                out.push(&s[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                out.push(&s[start..i]);
                i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' {
                    2
                } else {
                    1
                };
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

// --- codex path / authorization helpers --------------------------------------

/// `target` relative to `root`, or None outside it. A relative one is joined to
/// `base`, the hook payload's cwd, which can be a folder inside the project;
/// the Claude core's `normalize_target` uses the process cwd.
fn codex_normalize_target(root: &Path, base: &Path, target: &str) -> Option<String> {
    if target.is_empty() {
        return None;
    }
    let abs_target = abspath_of(&base.join(target));
    let abs_root = abspath_of(root);
    if abs_target == abs_root {
        return Some(String::new());
    }
    let sep = std::path::MAIN_SEPARATOR;
    let prefix = format!("{}{}", abs_root.to_string_lossy(), sep);
    let t = abs_target.to_string_lossy().into_owned();
    if t.starts_with(&prefix) {
        Some(t[prefix.len()..].replace(sep, "/"))
    } else {
        None
    }
}

fn is_worklist_citation(root: &Path, rel: &str) -> bool {
    let Some(leaf) = state_leaf(root, rel) else {
        return false;
    };
    leaf.starts_with(WORKLIST_CITATIONS_LEAF)
        && leaf.ends_with(".json")
        && !leaf[WORKLIST_CITATIONS_LEAF.len()..].contains('/')
}

/// guard-allows-decision-candidates-list, for the Codex branches: they name
/// their exemptions one by one, since the Claude list (`is_lifecycle_path`) also
/// holds the approval record.
fn is_decision_candidates_list(root: &Path, rel: &str) -> bool {
    state_leaf(root, rel).is_some_and(|leaf| leaf.starts_with(DECISION_CANDIDATES_LEAF))
}

fn is_coordination_file(root: &Path, rel: &str) -> bool {
    matches!(
        state_leaf(root, rel),
        Some(WORKLIST_INTENT_LEAF) | Some(WORKLIST_RESULT_LEAF)
    )
}

fn current_worklist_text(cwd: &Path) -> String {
    // Lossy for the same reason as last_user_text: an undecodable byte would
    // otherwise read as an empty worklist, i.e. no coverage for any path, and
    // deny every edit with a misleading reason. Our own file, so likelier to
    // carry an em-dash than a corrupt byte — but the failure mode is the same.
    std::fs::read(state_path(cwd, WORKLIST_LEAF))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// Codex `worklist_items` — the raw item array, for `_patch_removes_worklist_items`.
fn codex_worklist_items(cwd: &Path) -> Vec<Value> {
    let Ok(doc) = serde_json::from_str::<Value>(&current_worklist_text(cwd)) else {
        return Vec::new();
    };
    let Some(obj) = doc.as_object() else {
        return Vec::new();
    };
    match obj.get("items") {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// Codex `items_by_id_from_content`: skips non-dict items and non-string /
/// blank ids instead of collapsing the whole map (the Claude `items_by_id`
/// comprehension raises on a missing `id` and the except returns `{}`).
fn codex_items_by_id(content: &str) -> Vec<(String, Value)> {
    let Ok(doc) = serde_json::from_str::<Value>(content) else {
        return Vec::new();
    };
    let Some(items) = doc.get("items").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Value)> = Vec::new();
    for it in items {
        let Some(o) = it.as_object() else { continue };
        let Some(id) = o.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        if id.trim().is_empty() {
            continue;
        }
        // A repeated id keeps the last item.
        match out.iter_mut().find(|(k, _)| k == id) {
            Some(slot) => slot.1 = it.clone(),
            None => out.push((id.to_string(), it.clone())),
        }
    }
    out
}

// --- pending-intent gate (#130) ----------------------------------------------

/// Codex and Antigravity reach Bram by writing `.worklist-intent.json`: their
/// sandboxes block loopback. Claude and OpenCode call it directly. This goes by
/// the caller, not the policy: OpenCode's `patch` is judged by the Codex policy
/// and Antigravity by the Claude one.
fn uses_intent_file(caller: &str) -> bool {
    matches!(caller, "codex-rs" | "antigravity-rs")
}

/// How a refusal names the mutate route to `caller`.
fn worklist_mutate_route(caller: &str) -> &'static str {
    if uses_intent_file(caller) {
        "a `worklist-mutate` request in `.bram/.worklist-intent.json`"
    } else {
        "`POST /__worklist/mutate`"
    }
}

/// An example mutate call `caller` can make; `body` is the route's JSON body.
fn worklist_mutate_example(caller: &str, body: &str) -> String {
    if uses_intent_file(caller) {
        format!(
            "Example: write .bram/.worklist-intent.json as {{\"nonce\":\"<unique>\",\"route\":\"worklist-mutate\",\"body\":{body}}}, then read .bram/.worklist-result.json."
        )
    } else {
        format!(
            "Example: curl -4 -sS -X POST -d '{body}' http://127.0.0.1:$(cat .bram/.bram-port)/__worklist/mutate"
        )
    }
}

/// The pending-request gate as the Claude policy applies it: to Antigravity
/// only, since that policy also judges Claude and OpenCode. `None` lets the
/// write through, over a stale request included.
fn intent_pending_refusal(caller: &str, root: &Path, tool_label: &str) -> Option<String> {
    if !uses_intent_file(caller) {
        return None;
    }
    let (verdict, detail) = intent_write_verdict(root);
    (verdict == "deny").then(|| intent_pending_message(tool_label, &detail))
}

/// Whether a shell command that writes may write the request file. What it
/// writes to decides. Where that doesn't show the file, naming it counts,
/// unless the command also names the drafts folder: a draft's text may
/// mention the file.
fn bash_writes_intent_file(
    root: &Path,
    command: &str,
    normalize: impl Fn(&str) -> Option<String>,
) -> bool {
    if !command.contains(WORKLIST_INTENT_LEAF) {
        return false;
    }
    let written = match bash_write_targets(command) {
        BashWriteTarget::Paths(paths) => paths.iter().any(|raw| {
            normalize(raw).is_some_and(|rel| state_leaf(root, &rel) == Some(WORKLIST_INTENT_LEAF))
        }),
        BashWriteTarget::Unknown => false,
    };
    written || !command.contains(&state_rel(root, WORKLIST_DRAFTS_LEAF))
}

#[derive(Debug, Clone, PartialEq)]
enum IntentDetail {
    NoPending,
    StaleOverwrite,
    Pending {
        nonce: Option<String>,
        route: Option<String>,
        age_seconds: i64,
    },
}

fn intent_write_verdict(cwd: &Path) -> (&'static str, IntentDetail) {
    let path = state_path(cwd, WORKLIST_INTENT_LEAF);
    let Ok(meta) = std::fs::metadata(&path) else {
        return ("allow", IntentDetail::NoPending);
    };
    let Ok(modified) = meta.modified() else {
        return ("allow", IntentDetail::NoPending);
    };
    let mtime_ms = modified
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0);
    let age_seconds = (now_ms() - mtime_ms) / 1000.0;
    if age_seconds > INTENT_STALE_SECONDS {
        return ("allow", IntentDetail::StaleOverwrite);
    }
    let doc = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let field = |k: &str| {
        doc.as_ref()
            .and_then(|d| d.as_object())
            .and_then(|o| o.get(k))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };
    (
        "deny",
        IntentDetail::Pending {
            nonce: field("nonce"),
            route: field("route"),
            age_seconds: age_seconds as i64,
        },
    )
}

fn intent_pending_message(tool_label: &str, detail: &IntentDetail) -> String {
    let (nonce, route, age) = match detail {
        IntentDetail::Pending {
            nonce,
            route,
            age_seconds,
        } => (
            nonce.as_deref().unwrap_or("None"),
            route.as_deref().unwrap_or("None"),
            *age_seconds,
        ),
        _ => ("None", "None", 0),
    };
    format!(
        "{tool} blocked: .bram/.worklist-intent.json already holds a pending \
request (route={route}, nonce={nonce}, age={age}s) that has not drained yet. \
Wait for .bram/.worklist-result.json to appear, or retry once the prior \
request clears.",
        tool = tool_label,
        route = route,
        nonce = nonce,
        age = age
    )
}

// --- codex patch parsing ------------------------------------------------------

/// Concatenation of the string-valued `input` / `patch` / `content` / `command`
/// keys, each prefixed with a newline (Codex `patch_text`).
fn patch_text(tool_input: &Value) -> String {
    if let Some(s) = tool_input.as_str() {
        return s.to_string();
    }
    let Some(obj) = tool_input.as_object() else {
        return String::new();
    };
    let mut text = String::new();
    for key in ["input", "patch", "content", "command"] {
        if let Some(v) = obj.get(key).and_then(|v| v.as_str()) {
            text.push('\n');
            text.push_str(v);
        }
    }
    text
}

/// `^\*\*\* (?:Update File|Add File|Delete File|Move to): (.+?)\s*$` plus the `^\+\+\+
/// b/(.+?)\s*$` unified-diff fallback, in first-seen order so the violation
/// list (and therefore the deny message the reason is cut from) is
/// deterministic.
fn patch_targets(tool_input: &Value) -> Vec<String> {
    fn push(out: &mut Vec<String>, v: &str) {
        // `(.+?)\s*$`: trailing whitespace is not part of the path. A
        // whitespace-only remainder yields no target; no real patch has one.
        let trimmed = v.trim_end();
        if !trimmed.is_empty() && !out.iter().any(|e| e == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    let text = patch_text(tool_input);
    let mut out: Vec<String> = Vec::new();
    for line in py_splitlines(&text) {
        for head in [
            "*** Update File: ",
            "*** Add File: ",
            "*** Delete File: ",
            "*** Move to: ",
        ] {
            if let Some(rest) = line.strip_prefix(head) {
                push(&mut out, rest);
            }
        }
        if let Some(rest) = line.strip_prefix("+++ b/") {
            push(&mut out, rest);
        }
    }
    out
}

fn added_block_text(patch: &str) -> String {
    patch
        .split('\n')
        .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
        .map(|l| &l[1..])
        .collect::<Vec<_>>()
        .join("\n")
}

fn removed_block_text(patch: &str) -> String {
    patch
        .split('\n')
        .filter(|l| l.starts_with('-') && !l.starts_with("---"))
        .map(|l| &l[1..])
        .collect::<Vec<_>>()
        .join("\n")
}

/// worklist.json as a patch would leave it, whichever way its header spells the
/// path (Codex sends absolute ones): hunks applied, an added file's lines, or
/// nothing after a delete. None means "too unusual to apply confidently", which
/// routes the caller to the patch-text heuristics.
fn worklist_content_after_apply_patch(root: &Path, base: &Path, patch: &str) -> Option<String> {
    let lines = py_splitlines(patch);
    let names_board = |line: &str, head: &str| {
        line.strip_prefix(head)
            .and_then(|path| codex_normalize_target(root, base, path.trim_end()))
            .is_some_and(|rel| is_worklist_rel(root, &rel))
    };
    let mut content = current_worklist_text(root);
    let mut saw_worklist_update = false;
    let mut i = 0usize;
    while i < lines.len() {
        if names_board(lines[i], "*** Delete File: ") {
            saw_worklist_update = true;
            content.clear();
            i += 1;
            continue;
        }
        if names_board(lines[i], "*** Add File: ") {
            saw_worklist_update = true;
            i += 1;
            let added: Vec<&str> = lines[i..]
                .iter()
                .map_while(|l| l.strip_prefix('+'))
                .collect();
            i += added.len();
            content = added.join("\n");
            continue;
        }
        if !names_board(lines[i], "*** Update File: ") {
            i += 1;
            continue;
        }
        if content.is_empty() {
            return None;
        }
        saw_worklist_update = true;
        i += 1;
        while i < lines.len() {
            let line = lines[i];
            if line.starts_with("*** ") && line != "*** End of File" {
                break;
            }
            if !line.starts_with("@@") {
                i += 1;
                continue;
            }
            i += 1;
            let mut old_parts: Vec<&str> = Vec::new();
            let mut new_parts: Vec<&str> = Vec::new();
            while i < lines.len() {
                let hline = lines[i];
                if hline.starts_with("@@") || hline.starts_with("*** ") {
                    break;
                }
                if let Some(rest) = hline.strip_prefix(' ') {
                    old_parts.push(rest);
                    new_parts.push(rest);
                } else if let Some(rest) = hline.strip_prefix('-') {
                    old_parts.push(rest);
                } else if let Some(rest) = hline.strip_prefix('+') {
                    new_parts.push(rest);
                } else {
                    return None;
                }
                i += 1;
            }
            let old_text = old_parts.join("\n");
            let new_text = new_parts.join("\n");
            if !old_text.is_empty() {
                if !content.contains(&old_text) {
                    return None;
                }
                content = content.replacen(&old_text, &new_text, 1);
            } else if !new_text.is_empty() {
                return None;
            }
        }
    }
    if saw_worklist_update {
        Some(content)
    } else {
        None
    }
}

/// Whether the patch has a `*** Move to:` with worklist.json at either end.
fn patch_moves_worklist(root: &Path, base: &Path, patch: &str) -> bool {
    let is_board = |path: &str| {
        codex_normalize_target(root, base, path).is_some_and(|r| is_worklist_rel(root, &r))
    };
    let mut source_is_board = false;
    for line in py_splitlines(patch) {
        if let Some(from) = line.strip_prefix("*** Update File: ") {
            source_is_board = is_board(from.trim_end());
        } else if let Some(to) = line.strip_prefix("*** Move to: ") {
            if source_is_board || is_board(to.trim_end()) {
                return true;
            }
        }
    }
    false
}

// --- codex worklist validators -----------------------------------------------

/// `"<key>"\s*:\s*"([^"]*)"` over a text blob. `require_nonempty` selects the
/// `[^"]+` form `_ID_RE` uses.
fn json_key_string_values(text: &str, key: &str, require_nonempty: bool) -> Vec<String> {
    let c = chars(text);
    let needle = format!("\"{}\"", key);
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < c.len() {
        let Some(j) = lit(&c, i, &needle) else {
            i += 1;
            continue;
        };
        let j = ws0(&c, j);
        if j >= c.len() || c[j] != ':' {
            i += 1;
            continue;
        }
        let j = ws0(&c, j + 1);
        if j >= c.len() || c[j] != '"' {
            i += 1;
            continue;
        }
        let mut e = j + 1;
        while e < c.len() && c[e] != '"' {
            e += 1;
        }
        if e >= c.len() || (require_nonempty && e == j + 1) {
            i += 1;
            continue;
        }
        out.push(c[j + 1..e].iter().collect::<String>());
        i = e + 1;
    }
    out
}

/// `"files"\s*:\s*\[\s*"` — the files-array opener `_patch_adds_violating_
/// draft_only` counts alongside the `"file"` hits.
fn files_array_opener_count(text: &str) -> usize {
    let c = chars(text);
    let mut n = 0usize;
    let mut i = 0usize;
    while i < c.len() {
        let Some(j) = lit(&c, i, "\"files\"") else {
            i += 1;
            continue;
        };
        let j = ws0(&c, j);
        if j >= c.len() || c[j] != ':' {
            i += 1;
            continue;
        }
        let j = ws0(&c, j + 1);
        if j >= c.len() || c[j] != '[' {
            i += 1;
            continue;
        }
        let j = ws0(&c, j + 1);
        if j >= c.len() || c[j] != '"' {
            i += 1;
            continue;
        }
        n += 1;
        i = j + 1;
    }
    n
}

fn item_has_file(o: &serde_json::Map<String, Value>) -> bool {
    if let Some(f) = o.get("file").and_then(|v| v.as_str()) {
        if !f.trim().is_empty() {
            return true;
        }
    }
    if let Some(fs) = o.get("files").and_then(|v| v.as_array()) {
        for e in fs {
            if let Some(s) = e.as_str() {
                if !s.trim().is_empty() {
                    return true;
                }
            }
        }
    }
    false
}

/// A reminder may have no files yet (worklist-mechanics.md, Reminder items).
fn is_reminder_id(id: &str) -> bool {
    id.starts_with("reminder-")
}

type DraftViolations = Vec<(String, Vec<String>)>;

/// What a proposed item must have, for every provider: an `id`, the files it
/// touches (a reminder may have none), and no inline prose. None means the
/// content did not parse as JSON, which the callers read as no violation.
fn worklist_items_violating_draft_only(content: &str) -> Option<DraftViolations> {
    let doc: Value = serde_json::from_str(content).ok()?;
    let Some(items) = doc.get("items").and_then(|v| v.as_array()) else {
        return Some(Vec::new());
    };
    let mut bad: DraftViolations = Vec::new();
    for it in items {
        let Some(o) = it.as_object() else { continue };
        if o.get("status")
            .and_then(|v| v.as_str())
            .unwrap_or("proposed")
            != "proposed"
        {
            continue;
        }
        let mut violations: Vec<String> = Vec::new();
        let item_id = o.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if item_id.trim().is_empty() {
            violations.push("id".to_string());
        }
        if !item_has_file(o) && !is_reminder_id(item_id) {
            violations.push("file (or non-empty files array)".to_string());
        }
        let nonempty = |k: &str| {
            o.get(k)
                .and_then(|v| v.as_str())
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false)
        };
        if nonempty("before") {
            violations.push("inline `before` (move to .bram/worklist-drafts/<id>.md)".to_string());
        }
        if nonempty("after") {
            violations.push("inline `after` (move to .bram/worklist-drafts/<id>.md)".to_string());
        }
        if !violations.is_empty() {
            let label = if item_id.trim().is_empty() {
                "<no-id>"
            } else {
                item_id
            };
            bad.push((label.to_string(), violations));
        }
    }
    Some(bad)
}

/// Codex `_patch_adds_violating_draft_only`: the same rule applied to a patch's
/// added lines, for the case where the post-patch file could not be rebuilt.
fn patch_adds_violating_draft_only(patch: &str) -> DraftViolations {
    let added = added_block_text(patch);
    let ids: Vec<String> = json_key_string_values(&added, "id", true)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .collect();
    let file_hits = json_key_string_values(&added, "file", false)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .count();
    let files = file_hits + files_array_opener_count(&added);
    let reminders = ids.iter().filter(|id| is_reminder_id(id)).count();
    let befores = json_key_string_values(&added, "before", false)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .count();
    let afters = json_key_string_values(&added, "after", false)
        .into_iter()
        .filter(|v| !v.trim().is_empty())
        .count();
    let item_count = ids.len().max(files);
    let mut violations: Vec<String> = Vec::new();
    if item_count > 0 {
        if ids.len() < item_count {
            violations.push(format!("id (saw {} of {})", ids.len(), item_count));
        }
        if files + reminders < item_count {
            violations.push(format!("file or files (saw {} of {})", files, item_count));
        }
    }
    if befores > 0 {
        violations.push(format!(
            "inline `before` (move to .bram/worklist-drafts/<id>.md; saw {})",
            befores
        ));
    }
    if afters > 0 {
        violations.push(format!(
            "inline `after` (move to .bram/worklist-drafts/<id>.md; saw {})",
            afters
        ));
    }
    if violations.is_empty() {
        return Vec::new();
    }
    let label = ids
        .first()
        .cloned()
        .unwrap_or_else(|| "<missing-id>".into());
    vec![(label, violations)]
}

/// Codex `_patch_removes_worklist_items`.
fn patch_removes_worklist_items(cwd: &Path, patch: &str) -> Vec<(String, String)> {
    let mut old_items: Vec<(String, Value)> = Vec::new();
    for item in codex_worklist_items(cwd) {
        if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
            let id = id.to_string();
            match old_items.iter_mut().find(|(k, _)| *k == id) {
                Some(slot) => slot.1 = item.clone(),
                None => old_items.push((id, item.clone())),
            }
        }
    }
    let removed_ids = json_key_string_values(&removed_block_text(patch), "id", true);
    let readded_ids = json_key_string_values(&added_block_text(patch), "id", true);
    let mut ids: Vec<String> = removed_ids
        .into_iter()
        .filter(|id| !id.is_empty() && !readded_ids.contains(id))
        .collect();
    ids.sort();
    ids.dedup();
    let mut out = Vec::new();
    for id in ids {
        if let Some((_, item)) = old_items.iter().find(|(k, _)| *k == id) {
            out.push((id, item_status(item)));
        }
    }
    out
}

// --- codex deny messages -----------------------------------------------------

/// The reason code for those violations, as the Claude policy names them.
fn draft_only_reason(bad: &DraftViolations) -> &'static str {
    let has = |what: &str| {
        bad.iter()
            .any(|(_, v)| v.iter().any(|x| x.starts_with(what)))
    };
    if has("inline") {
        "worklist-inline-prose"
    } else if has("id") {
        "worklist-item-no-id"
    } else {
        "worklist-item-no-files"
    }
}

fn worklist_validation_error(bad: &DraftViolations, tool_name: &str) -> String {
    if bad.is_empty() {
        return format!("{} blocked: worklist validation failed.", tool_name);
    }
    let detail = bad
        .iter()
        .map(|(label, v)| format!("  - item {}: {}", label, v.join(", ")))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{tool} blocked: proposed worklist item(s) violate draft-only rule.\n{detail}\n\
Required for every proposed item: \"id\" (kebab-case identifier) and \"file\" \
(or \"files\" array for multi-file items; a `reminder-` item may have none). Prose must live in \
.bram/worklist-drafts/<id>.md (Markdown with `# Before` and `# After` \
sections); inline \"before\"/\"after\" keys in worklist.json are rejected. \
Write the draft file first, then add the metadata-only item to worklist.json.",
        tool = tool_name,
        detail = detail
    )
}

fn mechanical_worklist_change_error(
    removed: &[(String, String)],
    status_changed: &[(String, String, String)],
    tool_name: &str,
    caller: &str,
) -> String {
    let mut lines = vec![
        format!(
            "{} blocked: mechanical worklist state changes must go through \
{}, not a direct edit to `.bram/worklist.json`.",
            tool_name,
            worklist_mutate_route(caller)
        ),
        "Direct worklist edits are for proposing items or refining prose during iterate."
            .to_string(),
        "Use mutate for `prune` and `advance` after a verified `drop:` / `approved:` turn."
            .to_string(),
    ];
    if !removed.is_empty() {
        let detail = removed
            .iter()
            .map(|(id, st)| format!("\"{}\" (status={})", id, st))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("Removed item ids: {}", detail));
    }
    if !status_changed.is_empty() {
        let detail = status_changed
            .iter()
            .map(|(id, o, n)| format!("\"{}\" ({}->{})", id, o, n))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!("Status changes: {}", detail));
    }
    lines.push(worklist_mutate_example(
        caller,
        r#"{"op":"advance","ids":["item-id"],"status":"applied"}"#,
    ));
    lines.join("\n")
}

fn stale_worklist_version_error(
    old_version: i64,
    new_version: i64,
    new_present: bool,
    tool_name: &str,
) -> String {
    let detail = if new_present {
        format!(
            "You set version={}, but on-disk version is {}. Expected version={}.",
            new_version,
            old_version,
            old_version + 1
        )
    } else {
        format!(
            "Your write is missing the `version` field. On-disk version is {}; \
the new content must set version={}.",
            old_version,
            old_version + 1
        )
    };
    format!(
        "{} blocked: stale base on .bram/worklist.json. {} Re-read the file, \
base your edit on the current contents, and include the bumped version field. \
This guards against concurrent-writer races between your propose / apply_patch \
and other agents or the /__worklist/mutate route.",
        tool_name, detail
    )
}

// --- the codex pipeline -------------------------------------------------------

/// The Codex policy. `caller` is Codex, or OpenCode for its `patch` tool.
fn codex_decision(caller: &str, payload: &Value) -> ShadowVerdict {
    let cwd = payload_cwd(payload);
    let tool_name = str_field(payload, "tool_name");
    let ti = tool_input(payload);
    // freestyle-mode-host: before the marker check, because the record is
    // outside every project and a freestyle folder has no marker.
    if let Some(hit) = codex_writes_user_mode_record(&tool_name, &ti) {
        return codex_deny("host-owned-mode-record", USER_MODE_RECORD_BODY, &hit);
    }
    if tool_name == "Bash" {
        if let Some((reason, body)) = forge_refusal(&str_field(&ti, "command"), &cwd) {
            return codex_deny(reason, &body, "-");
        }
    }
    // As in the Claude policy, an edit is judged by the board of the project
    // the file is in, and anything else by the project it runs in.
    let session_root = find_project_root(&cwd.to_string_lossy());
    let mut roots: Vec<PathBuf> = session_root.into_iter().collect();
    if tool_name == "apply_patch" {
        for t in patch_targets(&ti) {
            match codex_target_root(&cwd, &t) {
                Some(root) if !roots.contains(&root) => roots.push(root),
                _ => {}
            }
        }
    }
    let mut verdict = codex_allow("passed-checks", "-");
    for root in &roots {
        verdict = codex_decision_in(root, &cwd, caller, payload, &tool_name, &ti);
        if verdict.decision == "deny" {
            break;
        }
    }
    verdict
}

/// The project a patch target belongs to.
fn codex_target_root(base: &Path, target: &str) -> Option<PathBuf> {
    let abs = abspath_of(&base.join(target));
    find_project_root(&abs.parent()?.to_string_lossy())
}

/// One call judged by one project's board.
fn codex_decision_in(
    root: &Path,
    base: &Path,
    caller: &str,
    payload: &Value,
    tool_name: &str,
    ti: &Value,
) -> ShadowVerdict {
    let covered = worklist_covered_files(root);
    let agent_id = str_field(payload, "agent_id");
    if !agent_id.trim().is_empty() {
        if let Some(v) = codex_subagent_verdict(root, base, tool_name, ti, &agent_id) {
            return v;
        }
    }
    if tool_name == "apply_patch" {
        return codex_apply_patch_branch(root, base, caller, ti, &covered);
    }
    if tool_name == "Bash" {
        return codex_bash_branch(root, base, ti, &covered);
    }
    if tool_name.starts_with("mcp__") {
        return codex_mcp_branch(root, caller, tool_name, ti, &covered);
    }
    codex_allow("passed-checks", "-")
}

/// The trace target when a patch, shell write or MCP write names the user's mode
/// record.
fn codex_writes_user_mode_record(tool_name: &str, tool_input: &Value) -> Option<String> {
    let named = if tool_name == "apply_patch" {
        patch_targets(tool_input)
    } else if tool_name == "Bash" {
        let command = str_field(tool_input, "command");
        let writes = bash_writes(&command) || has_redirect(&command);
        return (writes && bash_names_user_mode_record(&command)).then(|| "-".to_string());
    } else if tool_name.starts_with("mcp__") && mcp_is_mutation(tool_name) {
        let mut strings = Vec::new();
        collect_strings(tool_input, &mut strings);
        strings
    } else {
        return None;
    };
    named.into_iter().find(|s| is_user_mode_record(s))
}

/// codex-patch-subagent-rules: the two subagent rules for a call that carries
/// an `agent_id`. `None` leaves the call to its branch.
fn codex_subagent_verdict(
    root: &Path,
    base: &Path,
    tool_name: &str,
    tool_input: &Value,
    agent_id: &str,
) -> Option<ShadowVerdict> {
    let refuse = |reason: &str, body: &str, target: &str| {
        Some(codex_deny(reason, body, &codex_target(target)))
    };
    let worklist_write = |rel: &str| subagent_worklist_write_denied(root, Some(rel), agent_id);
    if tool_name == "apply_patch" {
        let text = patch_text(tool_input);
        for t in &patch_targets(tool_input) {
            let Some(rel) = codex_normalize_target(root, base, t) else {
                continue;
            };
            if worklist_write(&rel) {
                return refuse(
                    "subagent-worklist-write",
                    SUBAGENT_WORKLIST_WRITE_BODY,
                    &rel,
                );
            }
            if subagent_intent_write_denied(root, Some(&rel), agent_id, &text) {
                return refuse("subagent-lifecycle-call", SUBAGENT_LIFECYCLE_BODY, &rel);
            }
        }
    } else if tool_name == "Bash" {
        let command = str_field(tool_input, "command");
        if subagent_lifecycle_denied(&command, agent_id) {
            return refuse("subagent-lifecycle-call", SUBAGENT_LIFECYCLE_BODY, "-");
        }
        let writes =
            bash_writes(&command) || (has_redirect(&command) && redirect_is_write(&command));
        if writes {
            for raw in subagent_write_targets(&command) {
                let rel = codex_normalize_target(root, base, &raw);
                if rel.as_deref().is_some_and(worklist_write) {
                    return refuse("subagent-worklist-write", SUBAGENT_WORKLIST_WRITE_BODY, "-");
                }
            }
            if command.contains(WORKLIST_INTENT_LEAF) && !intent_text_is_read_only(&command) {
                return refuse("subagent-lifecycle-call", SUBAGENT_LIFECYCLE_BODY, "-");
            }
        }
    } else if tool_name.starts_with("mcp__") && mcp_is_mutation(tool_name) {
        let mut strings: Vec<String> = Vec::new();
        collect_strings(tool_input, &mut strings);
        for rel in &mcp_candidate_paths(tool_input, root, |s| codex_normalize_target(root, root, s))
        {
            if worklist_write(rel) {
                return refuse("subagent-worklist-write", SUBAGENT_WORKLIST_WRITE_BODY, rel);
            }
            if subagent_intent_write_denied(root, Some(rel), agent_id, &strings.join("\n")) {
                return refuse("subagent-lifecycle-call", SUBAGENT_LIFECYCLE_BODY, rel);
            }
        }
    }
    None
}

/// Best-effort trace target, mirroring `_HOOK_CTX["target"]`. The breadcrumb's
/// target field must stay whitespace-free, so a path with a space writes `-`.
fn codex_target(rel: &str) -> String {
    if rel.is_empty() || rel.chars().any(|c| c.is_whitespace()) {
        "-".to_string()
    } else {
        rel.to_string()
    }
}

fn codex_apply_patch_branch(
    root: &Path,
    base: &Path,
    caller: &str,
    tool_input: &Value,
    covered: &HashSet<String>,
) -> ShadowVerdict {
    let raw_targets = patch_targets(tool_input);
    let trace_target = raw_targets
        .first()
        .map(|t| codex_normalize_target(root, base, t).unwrap_or_else(|| t.clone()))
        .map(|t| codex_target(&t))
        .unwrap_or_else(|| "-".to_string());

    if raw_targets.is_empty() {
        return codex_deny(
            "patch-targets-unparsed",
            &"apply_patch blocked: could not parse target file(s) from the patch \
payload. Propose the change in .bram/worklist.json first so the guard can \
verify coverage."
                .to_string(),
            "-",
        );
    }

    let touches_worklist = raw_targets
        .iter()
        .any(|t| codex_normalize_target(root, base, t).is_some_and(|r| is_worklist_rel(root, &r)));
    if touches_worklist {
        let patch_body = patch_text(tool_input);
        if patch_moves_worklist(root, base, &patch_body) {
            return codex_deny(
                "worklist-moved-by-patch",
                "apply_patch blocked: a patch can't move a file onto .bram/worklist.json, or \
move it away. Change it in place with an `*** Update File` hunk.",
                &trace_target,
            );
        }
        match worklist_content_after_apply_patch(root, base, &patch_body) {
            Some(new_content) => {
                if let Some(bad) = worklist_items_violating_draft_only(&new_content) {
                    if !bad.is_empty() {
                        return codex_deny(
                            draft_only_reason(&bad),
                            &worklist_validation_error(&bad, "apply_patch"),
                            &trace_target,
                        );
                    }
                }
                let old_text = current_worklist_text(root);
                let (removed, status_changed) = worklist_state_changes(
                    &codex_items_by_id(&old_text),
                    &codex_items_by_id(&new_content),
                );
                if !removed.is_empty() || !status_changed.is_empty() {
                    return codex_deny(
                        "mechanical-worklist-change",
                        &mechanical_worklist_change_error(
                            &removed,
                            &status_changed,
                            "apply_patch",
                            caller,
                        ),
                        &trace_target,
                    );
                }
                let (old_has, old_version) = worklist_version_from_text(&old_text);
                let (new_has, new_version) = worklist_version_from_text(&new_content);
                if old_has && (!new_has || new_version != old_version + 1) {
                    return codex_deny(
                        "stale-worklist-version",
                        &stale_worklist_version_error(
                            old_version,
                            new_version,
                            new_has,
                            "apply_patch",
                        ),
                        &trace_target,
                    );
                }
            }
            None => {
                let removed = patch_removes_worklist_items(root, &patch_body);
                if !removed.is_empty() {
                    return codex_deny(
                        "mechanical-worklist-change",
                        &mechanical_worklist_change_error(&removed, &[], "apply_patch", caller),
                        &trace_target,
                    );
                }
                let bad = patch_adds_violating_draft_only(&patch_body);
                if !bad.is_empty() {
                    return codex_deny(
                        draft_only_reason(&bad),
                        &worklist_validation_error(&bad, "apply_patch"),
                        &trace_target,
                    );
                }
            }
        }
    }

    let session_root = find_project_root(&base.to_string_lossy());
    let mut violations: Vec<String> = Vec::new();
    for t in &raw_targets {
        if codex_target_root(base, t).as_deref() != Some(root) {
            continue; // another project's file, judged by its own board, or none's
        }
        let Some(rel) = codex_normalize_target(root, base, t) else {
            continue;
        };
        if is_worklist_rel(root, &rel)
            || is_worklist_draft(root, &rel)
            || is_worklist_citation(root, &rel)
            || is_decision_candidates_list(root, &rel)
        {
            continue;
        }
        if state_leaf(root, &rel) == Some(WORKLIST_RESULT_LEAF) {
            continue;
        }
        if state_leaf(root, &rel) == Some(WORKLIST_INTENT_LEAF) {
            let (verdict, detail) = intent_write_verdict(root);
            if verdict == "deny" {
                return codex_deny(
                    "intent-pending",
                    &intent_pending_message("apply_patch", &detail),
                    &trace_target,
                );
            }
            continue;
        }
        if let Some(w) = active_withdrawn_approval(root) {
            return codex_deny(
                "withdrawn-approval",
                &withdrawn_approval_body(&w),
                &trace_target,
            );
        }
        let (is_covered, _) = coverage_verdict(covered, &rel);
        let (bypassed, ..) = cross_root_bypass_verdict(root, &rel, session_root.as_deref());
        if is_covered || bypassed {
            if is_covered {
                trace_would_deny_unaddressed(root, "codex-rs", "apply_patch", &rel);
            }
            continue;
        }
        violations.push(rel);
    }
    if !violations.is_empty() {
        let bad = violations.join(", ");
        let message = format!(
            "apply_patch blocked: {} is not covered by any proposed or applied \
item in {}, and no fresh direct-edit authorization covers \
it. Propose the change in the worklist first (status: 'proposed'), wait for the \
user's approved: payload, then retry.{}",
            bad,
            state_rel(root, WORKLIST_LEAF),
            coverage_root_line(root)
        );
        let (reason, _) = deny_coverage_parts(&violations[0], Some(root), None, None);
        return codex_deny(reason, &message, &trace_target);
    }
    codex_allow("passed-checks", &trace_target)
}

fn codex_bash_branch(
    root: &Path,
    base: &Path,
    tool_input: &Value,
    covered: &HashSet<String>,
) -> ShadowVerdict {
    let command = tool_input
        .get("command")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if forge_issue_only_write(&command) {
        return codex_allow("forge-issue-only", "-");
    }
    if !bash_writes(&command) {
        // #299 (case 3) rides in through the quote-aware `has_redirect`.
        if has_redirect(&command) && !redirect_is_write(&command) {
            return codex_allow("bash-write-nonrepo-target", "-");
        }
        return codex_allow("passed-checks", "-");
    }
    if bash_writes_intent_file(root, &command, |raw| {
        codex_normalize_target(root, base, raw)
    }) {
        let (verdict, detail) = intent_write_verdict(root);
        if verdict == "deny" {
            return codex_deny(
                "intent-pending",
                &intent_pending_message("Bash", &detail),
                "-",
            );
        }
        if detail == IntentDetail::StaleOverwrite {
            return codex_allow("intent-stale-overwrite", "-");
        }
        return codex_allow("passed-checks", "-");
    }
    if command.contains(&state_rel(root, WORKLIST_DRAFTS_LEAF)) {
        return codex_allow("passed-checks", "-");
    }
    if let Some(w) = active_withdrawn_approval(root) {
        return codex_deny("withdrawn-approval", &withdrawn_approval_body(&w), "-");
    }
    if !covered.is_empty() || fresh_bypass(root, "*") {
        // issue-387: same coarse-allow refinement as the Claude Bash branch.
        trace_bash_would_deny(root, "codex-rs", &command, covered, |raw| {
            codex_normalize_target(root, base, raw)
        });
        return codex_allow("passed-checks", "-");
    }
    if push_cmd(&command) && post_commit_push_grace(root) {
        return codex_allow("post-commit-push-grace", "-");
    }
    let mut message = format!(
        "Bash blocked: this command writes to the filesystem or performs a sensitive side effect, and \
{} has no proposed or applied items covering the change. \
Propose the work in the worklist first, or have the user issue a direct-edit \
authorization.{}",
        state_rel(root, WORKLIST_LEAF),
        coverage_root_line(root)
    );
    if push_cmd(&command) {
        message.push_str(
            "\n  - This looks like a push. The user can click Push in the Commits \
tab; an agent push is allowed only in the 10-minute window after a gate commit \
(see judell/bram#283).",
        );
    }
    let token = write_patterns_token(&command, SkipPattern::None).unwrap_or_else(|| "?".into());
    let reason = format!(
        "bash-write-no-coverage:token={}:root={}",
        token,
        root.display()
    );
    codex_deny(reason, &message, "-")
}

fn codex_mcp_branch(
    root: &Path,
    caller: &str,
    tool_name: &str,
    tool_input: &Value,
    covered: &HashSet<String>,
) -> ShadowVerdict {
    if !mcp_is_mutation(tool_name) {
        return codex_allow("passed-checks", "-");
    }
    // Joined to the root, not the cwd: an MCP server resolves a relative path in
    // its own folder, and in a subfolder every bare word in the input (`x` as a
    // file's content) would read as a new file there.
    let candidates =
        mcp_candidate_paths(tool_input, root, |s| codex_normalize_target(root, root, s));
    if candidates.is_empty() {
        // judell/bram#384: same fix as the Claude branch above -- a
        // write-verb NAME with nothing in tool_input that structurally
        // resolves to a repo path is out of scope regardless of the name.
        // This replaces #360's fail-closed-with-bypass-first default (Codex
        // has no transcript opt-out at PreToolUse by design, so that side
        // never applied here anyway). See `trace_mcp_write_verb_no_candidates`
        // for the one residual this accepts and how it stays observable.
        trace_mcp_write_verb_no_candidates(root, "codex-rs", tool_name);
        return codex_allow("mcp-no-candidate-paths", "-");
    }
    if let Some(rel) = candidates.iter().find(|rel| is_worklist_rel(root, rel)) {
        return codex_deny(
            "mcp-worklist-write",
            &mcp_worklist_write_body(root, tool_name, caller),
            rel,
        );
    }
    let mut violations: Vec<String> = Vec::new();
    for rel in candidates.iter().cloned() {
        if state_leaf(root, &rel) == Some(WORKLIST_INTENT_LEAF) {
            let (verdict, detail) = intent_write_verdict(root);
            if verdict == "deny" {
                return codex_deny(
                    "intent-pending",
                    &intent_pending_message(tool_name, &detail),
                    &codex_target(&rel),
                );
            }
        }
        if is_worklist_draft(root, &rel)
            || is_worklist_citation(root, &rel)
            || is_decision_candidates_list(root, &rel)
            || is_coordination_file(root, &rel)
        {
            continue;
        }
        if let Some(w) = active_withdrawn_approval(root) {
            return codex_deny(
                "withdrawn-approval",
                &withdrawn_approval_body(&w),
                &codex_target(&rel),
            );
        }
        let (is_covered, _) = coverage_verdict(covered, &rel);
        if is_covered || fresh_bypass(root, &rel) {
            if is_covered {
                trace_would_deny_unaddressed(root, "codex-rs", tool_name, &rel);
            }
            continue;
        }
        violations.push(rel);
    }
    if !violations.is_empty() {
        let message = format!(
            "{} blocked: {} is not covered by any proposed or applied item in \
{}, and no fresh direct-edit authorization covers it. \
Propose the change in the worklist first, wait for the user's approved: \
payload, then retry.{}",
            tool_name,
            violations.join(", "),
            state_rel(root, WORKLIST_LEAF),
            coverage_root_line(root)
        );
        let (reason, _) = deny_coverage_parts(&violations[0], Some(root), None, None);
        return codex_deny(reason, &message, "-");
    }
    codex_allow("passed-checks", "-")
}

// --- Claude policy and shared core tests --------------------------------------

#[cfg(test)]
mod guard_policy_tests {
    use super::*;

    #[test]
    fn session_urls_deny_in_publishing_commands_only() {
        let cwd = std::env::temp_dir();
        // Inline -m trailer: the ~/budget shape.
        let (v, w) = session_url_verdict(
            "git commit -m \"Fix\n\nClaude-Session: https://claude.ai/code/session_01Eau\"",
            &cwd,
        );
        assert_eq!((v, w.as_str()), ("deny", "command-text"));
        // Forge write with the URL in the command line.
        let (v, _) = session_url_verdict(
            "gh issue comment 5 --body \"see https://claude.ai/code/session_abc\"",
            &cwd,
        );
        assert_eq!(v, "deny");
        // A grep mentioning the URL is a read — never captured.
        let (v, _) = session_url_verdict("grep -r claude.ai/code/ .bram/", &cwd);
        assert_eq!(v, "skip");
        // Clean commit passes.
        let (v, _) = session_url_verdict("git commit -m \"Honest message\"", &cwd);
        assert_eq!(v, "skip");
        // Message file carrying the trailer: read and denied, naming the file.
        let f = cwd.join(format!("bram-su-test-{}.txt", std::process::id()));
        std::fs::write(
            &f,
            "Subject\n\nClaude-Session: https://claude.ai/code/session_x\n",
        )
        .unwrap();
        let (v, w) = session_url_verdict(&format!("git commit -F {}", f.to_string_lossy()), &cwd);
        assert_eq!(v, "deny");
        assert!(w.ends_with(".txt"));
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn git_commit_detection_is_segment_scoped() {
        assert!(is_git_commit_command("git commit -m x"));
        assert!(is_git_commit_command("cd /x && git -C /y commit -F msg"));
        assert!(!is_git_commit_command("git log --oneline | head"));
        assert!(!is_git_commit_command("echo commit"));
    }

    #[test]
    fn opt_out_survives_an_undecodable_transcript() {
        // read_to_string returns Err on invalid UTF-8, which silently yielded
        // empty text and disabled opt-out matching entirely.
        let dir = std::env::temp_dir().join(format!("bram-enc-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let tp = dir.join("corrupt.jsonl");
        let mut bytes = serde_json::json!({
            "type": "user",
            "message": {"role": "user", "content": "please fix it just do it"}
        })
        .to_string()
        .into_bytes();
        bytes.push(b'\n');
        // A lone 0xFF is valid in no UTF-8 sequence.
        bytes.extend_from_slice(&[0xFF, 0xFE, b'\n']);
        std::fs::write(&tp, &bytes).unwrap();

        let text = last_user_text(tp.to_str().unwrap());
        assert!(
            has_opt_out(&text),
            "opt-out must survive undecodable bytes; got {text:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_ascii_transcript_reads_like_its_ascii_equivalent() {
        // Drafts are full of em-dashes; a non-ASCII transcript must behave
        // exactly as an ASCII one does.
        let dir = std::env::temp_dir().join(format!("bram-enc2-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let tp = dir.join("spicy.jsonl");
        std::fs::write(
            &tp,
            serde_json::json!({
                "type": "user",
                "message": {"role": "user", "content": "café — naïve 日本語 just do it"}
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        assert!(has_opt_out(&last_user_text(tp.to_str().unwrap())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn worklist_text_survives_undecodable_bytes() {
        // An unreadable worklist would otherwise present as "no items", i.e.
        // no coverage for any path, denying every edit with a wrong reason.
        let dir = std::env::temp_dir().join(format!("bram-enc3-{}", std::process::id()));
        let _ = crate::guard_policy::test_make_state_dir(&dir);
        let mut bytes =
            br#"{"items":[{"id":"a","status":"proposed","files":["src/x.rs"]}],"#.to_vec();
        bytes.extend_from_slice(&[0xFF]);
        bytes.extend_from_slice(br#""version":1}"#);
        std::fs::write(dir.join(WORKLIST_REL), &bytes).unwrap();
        let text = current_worklist_text(&dir);
        assert!(!text.is_empty(), "must not read as an empty worklist");
        assert!(text.contains("src/x.rs"), "content must survive: {text:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // issue-431-opt-out-in-outbound-turn
    #[test]
    fn opt_out_in_an_outbound_turn_file_counts() {
        let root = scratch("opt-out-outbound");
        let turns = root.join(".bram").join("outbound-turns");
        std::fs::create_dir_all(&turns).unwrap();
        let write_turn = |id: &str, text: &str| {
            std::fs::write(
                turns.join(format!("{}.json", id)),
                serde_json::json!({ "schema": 1, "id": id, "kind": "message", "mode": "", "text": text })
                    .to_string(),
            )
            .unwrap();
        };
        let transcript = root.join("t.jsonl");
        let payload_for = |frame: &str| {
            std::fs::write(
                &transcript,
                serde_json::json!({ "type": "user", "message": { "content": frame } }).to_string(),
            )
            .unwrap();
            serde_json::json!({ "transcript_path": transcript.to_string_lossy() })
        };
        // #431's message, verbatim.
        write_turn(
            "1791677856169-turn",
            "number the arrows so we see a record of the sequence\n\n7 and 8 should collapse into one step.\n\njust do it.",
        );
        let frame = "Read and follow this Bram turn: @.bram/outbound-turns/1791677856169-turn.json (end of Bram turn)";
        assert_eq!(
            opt_out_clears(&root, &payload_for(frame)).as_deref(),
            Some(frame)
        );
        // A wrapped message without the phrase does not opt out.
        write_turn("2-turn", "number the arrows\n\nthanks");
        assert!(opt_out_clears(
            &root,
            &payload_for("Read and follow this Bram turn: @.bram/outbound-turns/2-turn.json (end of Bram turn)")
        )
        .is_none());
        // A frame that tries to leave the directory is ignored.
        assert_eq!(
            outbound_turn_text(
                &root,
                "Read and follow this Bram turn: @.bram/outbound-turns/../x-turn.json"
            ),
            ""
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // guard-coverage-requires-begun-item
    #[test]
    fn would_deny_reason_separates_unstarted_proposals_from_begun_items() {
        let root = scratch("would-deny-reason");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({ "items": [
                { "id": "unstarted", "status": "proposed", "files": ["a.js"] },
                { "id": "begun", "status": "proposed", "begunAtMs": 1, "files": ["b.js"] },
                { "id": "done", "status": "applied", "files": ["c.js"] },
            ]})
            .to_string(),
        )
        .unwrap();
        assert_eq!(would_deny_reason(&root, "a.js"), "proposed-only-coverage");
        assert_eq!(would_deny_reason(&root, "b.js"), "general-turn-item-edit");
        assert_eq!(would_deny_reason(&root, "c.js"), "general-turn-item-edit");
        let ids = begun_item_ids(&root);
        assert!(ids.contains("begun") && ids.contains("done") && !ids.contains("unstarted"));
        let _ = std::fs::remove_dir_all(&root);
    }

    // judell/bram#512: the `would-deny` breadcrumb names the real caller, not
    // the policy that decided. `guard.rs` folds antigravity-rs (and
    // opencode-rs) into the Claude policy; before this the line read
    // `claude-rs would-deny …` beside an `antigravity-rs PreToolUse …` line
    // for the same evaluation, and read as two guards disagreeing.
    #[test]
    fn would_deny_breadcrumb_names_real_caller_not_policy() {
        let root = scratch("would-deny-caller");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        // The empty authorization file marks the repo managed and holds no
        // live grant, so the probe fires.
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({ "items": [
                { "id": "unstarted", "status": "proposed", "files": ["a.js"] },
            ]})
            .to_string(),
        )
        .unwrap();
        let payload = serde_json::json!({
            "tool_name": "Edit",
            "tool_input": {"file_path": root.join("a.js").to_string_lossy(), "old_string": "a", "new_string": "b"},
            "cwd": root.to_string_lossy(),
        });
        let v = shadow_worklist_decision_for("claude-rs", "antigravity-rs", &payload).unwrap();
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "covered-by-worklist-item")
        );
        let events = std::fs::read_to_string(root.join(".bram/bram-traces/hook-events.log"))
            .unwrap_or_default();
        let line = events
            .lines()
            .find(|l| l.contains(" would-deny "))
            .unwrap_or_else(|| panic!("no would-deny line in events: {events}"));
        // `<ts> <provider> would-deny <tool> target=… auth=none ctx=none reason=…`
        let mut fields = line.split_whitespace();
        let _ts = fields.next();
        assert_eq!(fields.next(), Some("antigravity-rs"), "line: {line}");
        assert_eq!(fields.next(), Some("would-deny"), "line: {line}");
        assert_eq!(fields.next(), Some("Edit"), "line: {line}");
        assert!(line.contains("target=a.js"), "line: {line}");
        assert!(
            line.contains("reason=proposed-only-coverage"),
            "line: {line}"
        );
        assert!(!events.contains("claude-rs would-deny"), "events: {events}");

        // The one-argument wrapper still names its provider as the caller.
        let v = shadow_worklist_decision("claude-rs", &payload).unwrap();
        assert_eq!(v.reason, "covered-by-worklist-item");
        let events = std::fs::read_to_string(root.join(".bram/bram-traces/hook-events.log"))
            .unwrap_or_default();
        assert!(
            events.contains("claude-rs would-deny Edit"),
            "events: {events}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bram-guard-policy-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    // --- bash write / read corpus --------------------------------------------

    #[test]
    fn bash_write_commands_are_writes() {
        let write_commands = [
            "echo x > out.txt",
            "printf x >> out.txt",
            "printf x | tee out.txt",
            "sed -i '' s/a/b/ file.txt",
            "perl -i -pe s/a/b/ file.txt",
            "python -c \"open('x', 'w').write('x')\"",
            "node -e \"require('fs').writeFileSync('x','x')\"",
            // #362: the conservative refusals the body inspector keeps —
            // expansion means the guard's text is not what node runs.
            "node -e \"console.log($HOME)\"",
            "node -e 'fetch(\"https://x.test\")'",
            "git commit -m test",
            "git push",
            "gh issue close 119 --repo judell/bram",
            "rm stale.txt",
            "mv a b",
            "cp a b",
            "truncate -s 0 file.txt",
            "bash -c 'echo x > out.txt'",
            "sh -c 'echo x > out.txt'",
            "echo hi > /dev/stdout",
            "cat > src-tauri/src/lib.rs",
            "cat > /tmp/b.md && git commit -m x",
        ];
        for c in write_commands {
            assert!(bash_writes(c), "{c}");
        }
    }

    #[test]
    fn bash_read_commands_are_reads() {
        let read_commands = [
            "ls -la",
            "rg Bash app/provider-hooks/claude-worklist-guard.py",
            "git status --short",
            // #362: Walt's confirmed false-positive class — pure-expression
            // node -e one-liners read nothing and print.
            "node -e \"console.log(1+1)\"",
            "node -e 'console.log(JSON.stringify({a: 1}))'",
            "git stash list",
            "git status --porcelain | grep modified",
            "gh issue view 119 --repo judell/bram",
            "python --version",
            "curl -I https://example.com",
            "git ls-files x >/dev/null 2>&1",
            "echo hi > /dev/null",
            "echo hi >> /dev/zero",
            "cat > /tmp/body.md",
            "cat > /private/tmp/x/body.md",
        ];
        for c in read_commands {
            assert!(!bash_writes(c), "{c}");
        }
    }

    // --- judell/bram#299: three deliberate divergences ----------------------

    #[test]
    fn issue_299_pure_forge_reads_are_reads() {
        // #299 case 1. No write pattern matches the bare forms; these pin
        // that, and forge_read_command makes it explicit.
        for c in [
            "gh issue list",
            "gh issue list --state all --json number,title,state,updatedAt --limit 200",
            "gh issue view 299 --json title,body",
            "glab issue list --state opened",
            "gh pr list --json number,title",
        ] {
            assert!(!bash_writes(c), "{c}");
            assert!(forge_read_command(c), "{c}");
        }
        // A jq comparison filter is the shape that actually got denied.
        let jq = "gh issue list --state all --json number --jq '.[]|select(.number > 200)'";
        assert!(!bash_writes(jq), "{jq}");
        // Still not a blanket exemption: a chained write is still a write.
        assert!(bash_writes("gh issue list && git commit -m x"));
    }

    #[test]
    fn issue_299_inline_python_c_reads_are_reads() {
        // #299 case 2: keyed on what the inline script does, not on `-c`.
        for c in [
            "python -c \"print(1)\"",
            "python3 -c 'import sys; print(sys.version)'",
            "python3 -c \"import json,sys; d=json.loads(sys.stdin.read()); print(len(d))\"",
        ] {
            assert!(!bash_writes(c), "{c}");
        }
        // Anything that touches a file, or that cannot be read, stays a write.
        for c in [
            "python -c \"open('x', 'w').write('x')\"",
            "python3 -c \"import shutil; shutil.rmtree('x')\"",
            "python3 -c \"import os; os.remove('x')\"",
            "python3 -c $SCRIPT",
        ] {
            assert!(bash_writes(c), "{c}");
        }
    }

    #[test]
    fn issue_299_quoted_comparison_is_not_a_redirect() {
        // #299 case 3: `>` / `>=` inside quotes is a comparison, not a redirect.
        for c in [
            "awk '$1 >= \"2026-08-28T06:16\"' file.txt",
            "sort -k1 f | awk '$2 > \"3\"'",
            "jq '.[] | select(.n > 5)' data.json",
            "grep -E \"a > b\" file",
        ] {
            assert!(!bash_writes(c), "{c}");
            assert!(!has_redirect(c), "{c}");
        }
        // Unquoted redirects still register.
        assert!(has_redirect("echo x > out.txt"));
        assert_eq!(redirect_targets("echo x > out.txt"), vec!["out.txt"]);
        assert_eq!(
            redirect_targets("cat > \"my file.txt\""),
            vec!["my file.txt"]
        );
    }

    // --- Bash write-target extraction (issue-387) ----------------------------

    fn bash_paths(command: &str) -> Vec<String> {
        match bash_write_targets(command) {
            BashWriteTarget::Paths(p) => p,
            BashWriteTarget::Unknown => panic!("expected Paths for: {command}"),
        }
    }

    fn bash_unknown(command: &str) -> bool {
        matches!(bash_write_targets(command), BashWriteTarget::Unknown)
    }

    #[test]
    fn bash_write_targets_redirects() {
        assert_eq!(bash_paths("echo hi > out.txt"), vec!["out.txt"]);
        assert_eq!(bash_paths("echo hi >> out.txt"), vec!["out.txt"]);
        assert_eq!(
            bash_paths("cat file1 > app/covered.js"),
            vec!["app/covered.js"]
        );
        assert_eq!(bash_paths("echo hi > \"my file.txt\""), vec!["my file.txt"]);
    }

    #[test]
    fn bash_write_targets_heredoc_masks_body_but_keeps_intro_target() {
        // The `>` on the introducer line is a real target; a `>` mentioned
        // inside the heredoc BODY (e.g. example shell text in a drafted
        // commit message) must not also be read as one.
        let cmd = "cat > app/covered.js <<'EOF'\nsee: echo hi > somewhere-else.txt\nEOF\n";
        assert_eq!(bash_paths(cmd), vec!["app/covered.js"]);
    }

    #[test]
    fn bash_write_targets_tee() {
        assert_eq!(bash_paths("echo hi | tee out.txt"), vec!["out.txt"]);
        assert_eq!(
            bash_paths("echo hi | tee -a out.txt"),
            vec!["out.txt"],
            "the -a append flag is not a target"
        );
        assert_eq!(
            bash_paths("echo hi | tee a.txt b.txt"),
            vec!["a.txt", "b.txt"]
        );
        assert!(bash_unknown("echo hi | tee -"), "lone '-' names no file");
    }

    #[test]
    fn bash_write_targets_unknown_on_expansion() {
        // A variable or command-substitution target cannot be trusted as the
        // literal path the shell will write -- decline rather than guess.
        assert!(bash_unknown("echo hi > \"$OUT\""));
        assert!(bash_unknown("echo hi > $OUT"));
        assert!(bash_unknown("echo hi > \"$(mktemp)\""));
        assert!(bash_unknown("echo hi > >(cat)"));
        // Nor can a line the grammar can't read.
        assert!(bash_unknown("echo ==; echo hi > out.txt"));
        assert!(bash_unknown("echo hi | tee \"$OUT\""));
    }

    #[test]
    fn bash_write_targets_unknown_for_shapes_outside_tractable_subset() {
        // These classify as writes (via write_patterns_token) but use shapes
        // this extractor does not attempt -- sed -i, rm, git, python -c.
        for c in [
            "sed -i 's/a/b/' file.txt",
            "rm file.txt",
            "git commit -am x",
            "python -c \"open('f','w').write('x')\"",
        ] {
            assert!(bash_writes(c), "expected a write: {c}");
            assert!(bash_unknown(c), "expected Unknown: {c}");
        }
    }

    #[test]
    fn bash_write_targets_dedupes() {
        assert_eq!(
            bash_paths("echo a > out.txt; echo b >> out.txt"),
            vec!["out.txt"]
        );
    }

    // --- forge_issue_only_write ----------------------------------------------

    #[test]
    fn forge_issue_only_exemption() {
        assert!(forge_issue_only_write("gh issue comment 5 --body-file f"));
        assert!(forge_issue_only_write("gh issue close 5"));
        assert!(forge_issue_only_write("gh issue reopen 5"));
        assert!(forge_issue_only_write(
            "gh issue edit 5 --title \"new title\""
        ));
        assert!(forge_issue_only_write("gh issue create --title x --body y"));
        assert!(!forge_issue_only_write(
            "gh issue comment 5 --body-file f && git commit -m x"
        ));
        assert!(!forge_issue_only_write("gh issue delete 5"));
        assert!(!forge_issue_only_write("gh issue transfer 5 other/repo"));
        assert!(!forge_issue_only_write("gh issue pin 5"));
        assert!(!forge_issue_only_write("gh issue lock 5"));
        assert!(!forge_issue_only_write("gh issue view 5"));
        assert!(!forge_issue_only_write("git commit -m x"));
    }

    // --- MCP surface ---------------------------------------------------------

    #[test]
    fn mcp_mutation_recognition() {
        for name in [
            "mcp__filesystem__write_file",
            "mcp__filesystem__edit_file",
            "mcp__filesystem__move_file",
            "mcp__filesystem__create_directory",
        ] {
            assert!(mcp_is_mutation(name), "{name}");
        }
        for name in [
            "mcp__filesystem__read_text_file",
            "mcp__filesystem__list_directory",
            "mcp__xmlui__xmlui_search_howto",
            "mcp__xmlui__xmlui_component_docs",
        ] {
            assert!(!mcp_is_mutation(name), "{name}");
        }
    }

    // --- opt-out reachability ------------------------------------------------

    fn transcript(dir: &Path, tag: &str, text: &str) -> String {
        let p = dir.join(format!("t-{}.jsonl", tag));
        let mut body = serde_json::json!({
            "type": "user",
            "message": {"content": [{"type": "text", "text": text}]},
        })
        .to_string();
        body.push('\n');
        body.push_str(
            &serde_json::json!({
                "type": "user",
                "message": {"content": [{"type": "tool_result", "text": ""}]},
            })
            .to_string(),
        );
        body.push('\n');
        std::fs::write(&p, body).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[test]
    fn opt_out_phrase_is_reachable_from_every_surface() {
        let td = scratch("optout");
        let t1 = transcript(&td, "a", "patch it, just do it");
        assert_eq!(last_user_text(&t1), "patch it, just do it");
        assert!(has_opt_out(&last_user_text(&t1)));
        let t2 = transcript(&td, "b", "skip the worklist");
        assert!(!has_opt_out(&last_user_text(&t2)));
        assert!(!has_opt_out(&last_user_text("")));

        let t3 = transcript(&td, "c", "do the build, just do it");
        assert!(opt_out_clears(&td, &serde_json::json!({"transcript_path": t3})).is_some());
        let t4 = transcript(&td, "d", "please do the build");
        assert!(opt_out_clears(&td, &serde_json::json!({"transcript_path": t4})).is_none());
        assert!(opt_out_clears(&td, &serde_json::json!({})).is_none());
        let _ = std::fs::remove_dir_all(&td);
    }

    // --- signature gates -----------------------------------------------------

    // #333: read-only listing forms of mutation-capable git verbs, and write
    // tokens inside quoted argument data. The adversarial half is the point:
    // every mutating neighbour must keep denying, and quoted-but-executed
    // interpreter bodies must stay classified as writes.
    #[test]
    fn bash_classifier_git_listing_forms_and_quoting() {
        // Case A: listing forms are read-only…
        for cmd in [
            "git tag",
            "git tag --contains f98b620d --sort=creatordate | head -2",
            "git tag --sort=creatordate --format='%(refname:short) %(creatordate)'",
            "git branch -r --contains origin/HEAD --format='%(refname:short)'",
            "git branch --merged main",
            "git -C /repo tag --points-at HEAD",
            "git tag --list",
            "git tag -l \"v0.6.*\"",
            "git tag --list | tail -20 && git status -sb && git log --oneline",
            "git stash list",
            "git stash show",
            "git branch",
            "git branch -a",
            "git branch --list \"issue-*\"",
        ] {
            assert!(!bash_writes(cmd), "should be read-only: {}", cmd);
        }
        // …and every mutating neighbour still denies.
        for cmd in [
            "git tag v1.0",
            "git tag --sort=refname v1.0",
            "git branch --format=x new-branch",
            "git branch --merged main -D old",
            "git tag -a v1.0 -m x",
            "git stash",
            "git stash pop",
            "git branch -d old",
            "git branch new-branch",
            "git branch --list && git push",
            "git commit -m \"x\"",
        ] {
            assert!(bash_writes(cmd), "must stay a write: {}", cmd);
        }

        // Case B: write tokens inside quoted argument data are data.
        for cmd in [
            "grep -n \"GIT_INDEX_FILE\\|git apply\\|--check\\|temp_dir\" src-tauri/src/lib.rs | head -40",
            "grep 'rm -rf' notes.md",
            "echo \"git push origin\"",
            "rg \"git checkout\" docs/",
        ] {
            assert!(!bash_writes(cmd), "quoted pattern is data: {}", cmd);
        }
        // Quoted-but-executed stays a write: the interpreter FLAG classifies.
        for cmd in [
            "sh -c \"rm -rf x\"",
            "bash -c 'git tag v1'",
            "python3 -c 'open(\"f\",\"w\").write(\"x\")'",
            "rm \"some file.txt\"",
            "git commit -m \"just listing things: git tag --list\"",
        ] {
            assert!(bash_writes(cmd), "must stay a write: {}", cmd);
        }
        // Unterminated quote: masking declines, flat scan rules — over-deny.
        // (`|` is a word boundary; a bare `"` never was, which is why the
        // token needs the pipe in front to demonstrate the fallback.)
        assert!(bash_writes("grep \"x\\|rm -rf notes.md"));
        assert!(!bash_writes("grep \"x\\|rm -rf\" notes.md"));

        // The classifier names its evidence.
        assert_eq!(
            write_patterns_token("rm x", SkipPattern::None).as_deref(),
            Some("rm")
        );
        assert_eq!(
            write_patterns_token("git tag v1", SkipPattern::None).as_deref(),
            Some("git tag")
        );
        assert_eq!(
            write_patterns_token("git tag --list", SkipPattern::None),
            None
        );
    }

    // #331: the fixture gap that shipped the bug — every prior test passed a
    // bare path. Quoted paths (the idiomatic Windows spelling) and MSYS paths
    // never parsed; the guard then blamed the signature it had never read.
    #[test]
    fn body_file_quoted_and_msys_paths() {
        let td = scratch("sig331");
        let signed = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        let body_path = td.join("signed.md");
        std::fs::write(&body_path, signed).unwrap();

        // Double-quoted absolute path reads and verifies.
        let quoted_abs = format!("gh issue comment 5 --body-file \"{}\"", body_path.display());
        assert_eq!(
            crossboundary_signature_verdict(&quoted_abs, &td).0,
            "signed"
        );

        // Single-quoted relative path resolves against cwd.
        assert_eq!(
            crossboundary_signature_verdict("gh issue comment 5 --body-file 'signed.md'", &td).0,
            "signed"
        );

        // An unreadable named file is unparsed WITH the distinguishing
        // detail — the deny site formats this as
        // crossboundary-unparsed:body-file-unreadable, never as unsigned.
        assert_eq!(
            crossboundary_signature_verdict(
                "gh issue comment 5 --body-file \"/nope/missing.md\"",
                &td
            ),
            ("unparsed", "body-file-unreadable")
        );

        // MSYS mapping is pure and testable everywhere; call sites gate on
        // Windows. /tmp must not read as a drive.
        assert_eq!(
            msys_drive_path("/c/Users/jon/body.md").as_deref(),
            Some("C:/Users/jon/body.md")
        );
        assert_eq!(msys_drive_path("/tmp/body.md"), None);
        assert_eq!(msys_drive_path("relative/path.md"), None);

        // Quote stripping preserves backslashes byte-for-byte: unquote_shell's
        // \n unescaping would corrupt C:\Users\jon\new\b.md.
        assert_eq!(
            strip_surrounding_quotes("\"C:\\Users\\jon\\new\\b.md\""),
            "C:\\Users\\jon\\new\\b.md"
        );
        assert_eq!(strip_surrounding_quotes("'x.md'"), "x.md");
        assert_eq!(strip_surrounding_quotes("\"mismatched'"), "\"mismatched'");

        let _ = std::fs::remove_dir_all(&td);
    }

    // issue-352: a gate click writing the shared single-slot file must not
    // revoke a live direct-edit grant — the grant lives in its own sidecar.
    // Replays the Budget-project timeline: grant written, unrelated Drop
    // recorded 20s later, the authorized edit must still pass.
    #[test]
    fn direct_edit_grant_survives_gate_click_clobber() {
        let td = scratch("sig352");
        crate::guard_policy::test_make_state_dir(&td).unwrap();
        let now = now_ms() as i64;
        // The grant, in its sidecar (new-binary shape).
        std::fs::write(
            td.join(DIRECT_EDIT_REL),
            format!(
                "{{\"kind\":\"direct-edit\",\"issued_at_ms\":{},\"issuedAtMs\":{},\"paths\":[\"*\"]}}",
                now, now
            ),
        )
        .unwrap();
        // The unrelated gate click, replacing the shared slot entirely.
        std::fs::write(
            td.join(AUTH_REL),
            format!(
                "{{\"kind\":\"drop\",\"ids\":[\"belt-tightening-log\"],\"issued_at_ms\":{}}}",
                now
            ),
        )
        .unwrap();
        assert!(fresh_bypass(&td, "README.md"), "the grant must survive");
        // A stale sidecar grant reports stale, not absent, and does not pass.
        std::fs::write(
            td.join(DIRECT_EDIT_REL),
            format!(
                "{{\"kind\":\"direct-edit\",\"issued_at_ms\":{},\"issuedAtMs\":{},\"paths\":[\"*\"]}}",
                now - 2 * 3_600_000,
                now - 2 * 3_600_000
            ),
        )
        .unwrap();
        assert_eq!(bypass_lookup_detail(&td, "README.md"), (false, "stale"));
        let _ = std::fs::remove_dir_all(&td);
    }

    // #347: the two extractor defects found retrofitting signatures, plus the
    // --input route they forced as a workaround.
    #[test]
    fn body_file_field_syntax_quotes_and_input() {
        let td = scratch("sig347");
        let signed = "Jon's Claude (main thread, Fable 5, macOS) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        let body_path = td.join("signed.md");
        std::fs::write(&body_path, signed).unwrap();

        // gh api field syntax: the file is AFTER the @ — previously the
        // whole `body=@/path` token was opened as the path and a readable
        // signed body was denied unreadable.
        let api_patch = format!(
            "gh api repos/judell/bram/issues/comments/1 -X PATCH -F body=@{}",
            body_path.display()
        );
        assert_eq!(crossboundary_signature_verdict(&api_patch, &td).0, "signed");

        // -F key=value with no @ names no file; the real --body-file later
        // in the command is the one verified.
        let inline_field = format!(
            "gh api repos/judell/bram/issues/comments/1 -X PATCH -F state=open --body-file {}",
            body_path.display()
        );
        assert_eq!(
            crossboundary_signature_verdict(&inline_field, &td).0,
            "signed"
        );

        // A flag-shaped substring inside a quoted argument is prose, not a
        // flag — filing #347 itself was denied on its own --title.
        let quoted_title = format!(
            "gh issue create --title \"Guard mis-parses gh api -F body=@file: prefix left\" --body-file {}",
            body_path.display()
        );
        assert_eq!(
            crossboundary_signature_verdict(&quoted_title, &td).0,
            "signed"
        );

        // Unreadable field-syntax file: denied naming the BARE path.
        assert_eq!(
            crossboundary_body(
                "gh api repos/judell/bram/issues/comments/1 -X PATCH -F body=@/nope/missing.md",
                &td
            ),
            (None, "body-file-unreadable")
        );
        assert_eq!(
            body_file_arg("gh api x -X PATCH -F body=@/nope/missing.md").as_deref(),
            Some("/nope/missing.md")
        );

        // --input: signed JSON body verifies; missing body field fails open
        // as metadata-only; unreadable and unparseable stay denied.
        let payload = td.join("payload.json");
        std::fs::write(&payload, serde_json::json!({ "body": signed }).to_string()).unwrap();
        let input_cmd = format!(
            "gh api repos/judell/bram/issues/comments/1 -X PATCH --input {}",
            payload.display()
        );
        assert_eq!(
            crossboundary_signature_verdict(&input_cmd, &td),
            ("signed", "input-json-body")
        );
        let meta_only = td.join("meta.json");
        std::fs::write(&meta_only, "{\"state\":\"closed\"}").unwrap();
        let meta_cmd = format!(
            "gh api repos/judell/bram/issues/comments/1 -X PATCH --input {}",
            meta_only.display()
        );
        assert_eq!(
            crossboundary_signature_verdict(&meta_cmd, &td),
            ("unparsed", "input-json-no-body")
        );
        assert_eq!(
            crossboundary_signature_verdict(
                "gh api repos/judell/bram/issues/comments/1 -X PATCH --input /nope/missing.json",
                &td
            ),
            ("unparsed", "input-file-unreadable")
        );
        let not_json = td.join("not.json");
        std::fs::write(&not_json, "not json at all").unwrap();
        let bad_cmd = format!(
            "gh api repos/judell/bram/issues/comments/1 -X PATCH --input {}",
            not_json.display()
        );
        assert_eq!(
            crossboundary_signature_verdict(&bad_cmd, &td),
            ("unparsed", "input-json-unparseable")
        );

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn crossboundary_signature_gates() {
        let td = scratch("sig");
        let signed = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        let unsigned = "Vendored the build; the tooltip renders.";
        let verdict = |cmd: &str| crossboundary_signature_verdict(cmd, &td).0;

        assert_eq!(verdict("gh issue view 12 --repo xmlui-org/xmlui"), "skip");
        assert_eq!(verdict("ls -la"), "skip");
        // #363: forge-write text INSIDE a heredoc body is content, not a
        // command — Walt's exact shape (a local draft whose prose says how
        // to file it later) must not be screened as a forge write.
        assert_eq!(
            verdict(
                "cat > some-draft.md <<'EOF'\n# Draft\n\nTo file later: gh issue create --repo judell/bram --body-file some-draft.md\nEOF"
            ),
            "skip"
        );
        // The compound write-then-post shape stays covered: the gh half
        // sits OUTSIDE the heredoc mask, so #331's screening still applies.
        assert_eq!(
            verdict(
                "cat > b.md <<'EOF'\ndraft body\nEOF\ngh issue create --repo judell/bram --body-file b.md"
            ),
            "unparsed"
        );
        // Unterminated heredoc: body and command can't be separated —
        // masking falls back to raw text and today's conservative screen.
        assert_eq!(
            verdict("cat > c.md <<'EOF'\ngh issue create --repo judell/bram --body-file c.md"),
            "unparsed"
        );
        assert_eq!(
            verdict(&format!("gh issue comment 5 --body \"{}\"", unsigned)),
            "unsigned"
        );
        assert_eq!(
            verdict(&format!("gh issue comment 5 --body \"{}\"", signed)),
            "signed"
        );
        assert_eq!(
            verdict(&format!(
                "gh issue comment 5 --repo judell/bram --body \"{}\"",
                unsigned
            )),
            "unsigned"
        );
        assert!(!td.join(".git").join("config").exists());
        assert_eq!(
            verdict(&format!(
                "gh issue comment 5 --repo xmlui-org/xmlui --body \"{}\"",
                signed
            )),
            "signed"
        );
        assert_eq!(
            verdict(&format!(
                "gh issue comment 5 --repo xmlui-org/xmlui --body \"{}\"",
                unsigned
            )),
            "unsigned"
        );
        assert_eq!(
            verdict(&format!("gh pr comment 9 --body \"{}\"", unsigned)),
            "unsigned"
        );
        assert_eq!(
            verdict(&format!("glab issue note 3 -m \"{}\"", unsigned)),
            "unsigned"
        );
        assert_eq!(verdict("gh issue comment 5 --body-file -"), "unparsed");
        assert_eq!(
            verdict("gh issue comment 5 --body-file /nope/missing.md"),
            "unparsed"
        );
        assert_eq!(verdict("gh issue comment 5"), "unparsed");
        assert_eq!(verdict("gh issue close 5"), "skip");

        let body_path = td.join("comment.md");
        std::fs::write(&body_path, signed).unwrap();
        assert_eq!(
            crossboundary_signature_verdict(
                &format!("gh issue comment 5 --body-file {}", body_path.display()),
                &td
            ),
            ("signed", "body-file")
        );

        // Version-first canonical form is signed too. The version slot is
        // checked SEPARATELY from signedness, so a stale one is still "signed"
        // here; signature_version_verdict is what denies it.
        let versioned = "Jon's Claude (Bram 0.6.5, main thread, Fable 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        assert_eq!(
            verdict(&format!("gh issue comment 5 --body \"{}\"", versioned)),
            "signed"
        );

        let _ = std::fs::remove_dir_all(&td);
    }

    // guard-checks-the-signature-version: the three cases the item's
    // acceptance names — present-and-wrong denied, correct allowed, absent
    // allowed. The live failure this reproduces is tau#1, signed "Bram 0.6.7"
    // and filed 10h26m after that project's own marker said 0.6.8.
    #[test]
    fn signature_version_mismatch_is_denied_but_absence_is_not() {
        let td = scratch("sigver");
        let current = env!("CARGO_PKG_VERSION");
        let sig = |v: &str| {
            format!(
                "Jon's Claude (Bram {}, main thread, Opus 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):\n\nBody.",
                v
            )
        };
        let v = |cmd: &str| signature_version_verdict(cmd, &td);

        // Present and WRONG -> denied, and the detail carries the SIGNED
        // version (not the running one) so the trace names what was claimed.
        let stale = v(&format!(
            "gh issue comment 5 --repo judell/bram --body \"{}\"",
            sig("0.6.7-not-a-real-build")
        ));
        assert_eq!(stale.0, "mismatch");
        assert_eq!(stale.1, "0.6.7-not-a-real-build");

        // Present and correct -> allowed.
        assert_eq!(
            v(&format!(
                "gh issue comment 5 --repo judell/bram --body \"{}\"",
                sig(current)
            ))
            .0,
            "ok"
        );

        // ABSENT -> allowed. The soft rollout is deliberate; this check is
        // strictly narrower than requiring a version slot, and older threads
        // remain valid text.
        let unversioned = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        assert_eq!(
            v(&format!(
                "gh issue comment 5 --repo judell/bram --body \"{}\"",
                unversioned
            ))
            .0,
            "ok"
        );

        // Not a forge write, and an unsigned body, are both somebody else's
        // verdict — this check must not claim them.
        assert_eq!(v("ls -la").0, "skip");
        assert_eq!(
            v("gh issue comment 5 --body \"no signature here\"").0,
            "skip"
        );
        assert_eq!(
            v("gh issue comment 5 --body-file /nope/missing.md").0,
            "skip"
        );

        // The deny text names both versions, so the agent does not have to
        // guess which one the guard thinks is right.
        let msg = stale_signature_version_message("0.6.7", &stale.2);
        assert!(msg.contains("0.6.7"), "{msg}");
        assert!(msg.contains(current), "{msg}");
        assert!(msg.contains("guard's build"), "{msg}");
        // No instance recorded a version, so the sidecar isn't cited.
        assert!(
            msg.ends_with(&format!("Sign with \"Bram {current}\" and retry.")),
            "{msg}"
        );

        let _ = std::fs::remove_dir_all(&td);
    }

    // The running instance's version, recorded in `.bram-port.json`, decides
    // the verdict; the guard's compiled version is only the fallback (the
    // 2026-11-10 incident: instance 0.8.5, guard rebuilt to 0.8.6).
    #[test]
    fn signature_version_prefers_the_running_instance_sidecar() {
        let td = scratch("sigver-sidecar");
        let current = env!("CARGO_PKG_VERSION");
        let recorded = "9.9.9-running";
        let sig = |v: &str| {
            format!(
                "gh issue comment 5 --repo judell/bram --body \"Jon's Claude (Bram {}, main thread, Opus 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):\n\nBody.\"",
                v
            )
        };

        // No sidecar: today's behavior, compared against the guard build.
        let none = signature_version_verdict(&sig(recorded), &td);
        assert_eq!(none.0, "mismatch");
        assert_eq!(none.2.source, "guard build");
        assert_eq!(signature_version_verdict(&sig(current), &td).0, "ok");

        // Sidecar without a usable version: still the guard build.
        crate::guard_policy::test_make_state_dir(&td).unwrap();
        let sidecar = td.join(".bram").join(".bram-port.json");
        std::fs::write(&sidecar, "{\"schema\":1,\"version\":\"\"}").unwrap();
        assert_eq!(signature_version_verdict(&sig(current), &td).0, "ok");

        // Sidecar with a version that differs from the compiled one.
        std::fs::write(
            &sidecar,
            format!("{{\"schema\":1,\"version\":\"{recorded}\"}}"),
        )
        .unwrap();
        let ok = signature_version_verdict(&sig(recorded), &td);
        assert_eq!(ok.0, "ok");
        assert_eq!(ok.2.source, "running instance");
        let bad = signature_version_verdict(&sig(current), &td);
        assert_eq!(bad.0, "mismatch");
        assert_eq!(bad.1, current);
        let msg = stale_signature_version_message(&bad.1, &bad.2);
        assert!(
            msg.contains("the running instance is 9.9.9-running"),
            "{msg}"
        );

        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn parse_agent_signature_version_slot() {
        // (a) new canonical form: version leads the parenthetical.
        let sig = parse_agent_signature(
            "Jon's Claude (Bram 0.6.5, main thread, Fable 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):",
        )
        .expect("versioned signature should parse");
        assert_eq!(sig.version, Some("0.6.5"));
        assert_eq!(sig.model, "Fable 5");
        assert_eq!(sig.os, Some("macOS"));
        assert_eq!(sig.machine, Some("Tuck"));
        assert_eq!(sig.project, "Bram");
        assert_eq!(sig.locator, "github.com/judell/bram");

        // (b) old five-slot form (no version) still parses, version None.
        let sig = parse_agent_signature(
            "Jon's Claude (main thread, Fable 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):",
        )
        .expect("five-slot signature should parse");
        assert_eq!(sig.version, None);
        assert_eq!(sig.model, "Fable 5");
        assert_eq!(sig.os, Some("macOS"));
        assert_eq!(sig.machine, Some("Tuck"));

        // (c) old two-slot form still parses, version None.
        let sig = parse_agent_signature(
            "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):",
        )
        .expect("two-slot signature should parse");
        assert_eq!(sig.version, None);
        assert_eq!(sig.model, "Opus 5");
        assert_eq!(sig.os, None);
        assert_eq!(sig.machine, None);

        // (d) "Bramble 5" is not a version — the exact "Bram " prefix is
        // required — so it's read as the thread slot, fails thread
        // validation, and the whole parse fails.
        assert!(parse_agent_signature(
            "Jon's Claude (Bramble 5, main thread, Fable 5) speaking from the Bram project (github.com/judell/bram):",
        )
        .is_none());

        // (e) opencode-signature-and-conventions: OpenCode signs as itself,
        // with the model it is actually running in the model slot.
        let sig = parse_agent_signature(
            "Asish's OpenCode (Bram 0.7.7, main thread, deepseek-v4.1-flash, macOS, Mac) speaking from the Bram project (github.com/judell/bram):",
        )
        .expect("OpenCode signature should parse");
        assert_eq!(sig.model, "deepseek-v4.1-flash");
        assert_eq!(sig.locator, "github.com/judell/bram");
        // Any other agent name still fails, so a typo can't pass as signed.
        assert!(parse_agent_signature(
            "Asish's Opencode (Bram 0.7.7, main thread, x, macOS, Mac) speaking from the Bram project (github.com/judell/bram):",
        )
        .is_none());

        // (f) antigravity-signature-and-conventions: agy signs as
        // `Antigravity`, the product name, not its `agy` command. Miscased
        // or abbreviated names still fail.
        let sig = parse_agent_signature(
            "Asish's Antigravity (Bram 0.8.1, main thread, Gemini 3.8 Flash, macOS, Mac) speaking from the Bram project (github.com/judell/bram):",
        )
        .expect("Antigravity signature should parse");
        assert_eq!(sig.model, "Gemini 3.8 Flash");
        assert_eq!(sig.locator, "github.com/judell/bram");
        for wrong in ["AntiGravity", "antigravity", "agy"] {
            assert!(
                parse_agent_signature(&format!(
                    "Asish's {wrong} (Bram 0.8.1, main thread, x, macOS, Mac) speaking from the Bram project (github.com/judell/bram):",
                ))
                .is_none(),
                "{wrong} must not parse as signed"
            );
        }
    }

    // forge-signature-as-expander: the expander form and the one-line form
    // parse to the same fields; every consumer reads through one parser.
    const EXPANDER: &str = "<details>\n<summary>Jon's Claude speaking from github.com/judell/bram</summary>\n\n- Bram: v0.8.6\n- Model: Opus 5.5\n- Subagent: none\n- OS: macOS\n- Machine: Tuck\n</details>\n";

    fn git_scratch(name: &str, origin: &str) -> std::path::PathBuf {
        let td = scratch(name);
        std::fs::create_dir_all(td.join(".git").join("refs")).unwrap();
        std::fs::create_dir_all(td.join(".git").join("objects")).unwrap();
        std::fs::write(td.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(
            td.join(".git").join("config"),
            format!("[core]\n\trepositoryformatversion = 0\n\tbare = false\n[remote \"origin\"]\n\turl = {origin}\n"),
        )
        .unwrap();
        td
    }

    #[test]
    fn expander_and_one_line_forms_parse_equal() {
        let one = "Jon's Claude (Bram 0.8.6, main thread, Opus 5.5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):";
        let (a, span_a) = parse_body_signature(one).expect("one-line");
        let (b, span_b) = parse_body_signature(EXPANDER).expect("expander");
        assert_eq!(span_a, 0..one.len());
        assert_eq!(&EXPANDER[span_b.clone()], EXPANDER.trim_end());
        assert_eq!(a.version, Some("0.8.6"));
        assert_eq!(b.version, Some("0.8.6"));
        assert_eq!(a.model, b.model);
        assert_eq!(a.os, b.os);
        assert_eq!(a.machine, b.machine);
        assert_eq!(a.project, "Bram");
        assert_eq!(b.project, "bram");
        assert_eq!(a.locator, b.locator);
        assert_eq!(a.speaker, "Jon's Claude");
        assert_eq!(b.speaker, "Jon's Claude");

        // No bullet marker, extra whitespace, no v prefix, optional fields.
        let loose = "<details>\n<summary>  Asish's Codex speaking from gitlab.com/g/s/p </summary>\n\n Bram:   0.8.6 \nModel:gpt-5.2\n</details>";
        let (c, _) = parse_body_signature(loose).expect("loose");
        assert_eq!(c.version, Some("0.8.6"));
        assert_eq!(c.model, "gpt-5.2");
        assert_eq!(c.machine, None);
        assert_eq!(c.project, "p");
        assert_eq!(c.locator, "gitlab.com/g/s/p");

        // Model is required; the agent name is checked.
        let no_model = EXPANDER.replace("- Model: Opus 5.5\n", "");
        assert!(parse_body_signature(&no_model).is_none());
        let bad_agent = EXPANDER.replace("Claude", "Bot");
        assert!(parse_body_signature(&bad_agent).is_none());
    }

    #[test]
    fn expander_signature_locator_and_version_are_checked() {
        let td = git_scratch("signature-expander", "https://github.com/judell/bram.git");
        assert!(body_is_signed(&format!("{EXPANDER}\nBody."), &td));
        let wrong = EXPANDER.replace("github.com/judell/bram", "github.com/xmlui-org/xmlui");
        assert!(!body_is_signed(&format!("{wrong}\nBody."), &td));

        // Opener + expander (the PR form) is signed; an over-cap opener is not.
        let opener = "Lets Bram file PRs.\n\n";
        assert!(body_is_signed(&format!("{opener}{EXPANDER}"), &td));
        let long = format!(
            "{}\n\n{EXPANDER}",
            "word ".repeat(DETAILS_SUMMARY_OPENER_MAX / 4)
        );
        assert!(!body_is_signed(&long, &td));

        // Version mismatch against the recorded running instance.
        let state = td.join(".bram");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(state.join(".gitignore"), "*\n").unwrap();
        std::fs::write(state.join(".bram-port.json"), r#"{"version":"0.9.0"}"#).unwrap();
        let p = td.join("c.md");
        std::fs::write(&p, EXPANDER).unwrap();
        let cmd = format!("gh issue comment 5 --body-file {}", p.display());
        let (verdict, signed, _) = signature_version_verdict(&cmd, &td);
        assert_eq!(verdict, "mismatch");
        assert_eq!(signed, "0.8.6");
        std::fs::write(state.join(".bram-port.json"), r#"{"version":"0.8.6"}"#).unwrap();
        assert_eq!(signature_version_verdict(&cmd, &td).0, "ok");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn expander_block_is_not_the_posts_fold() {
        let td = git_scratch(
            "signature-expander-fold",
            "https://github.com/judell/bram.git",
        );
        let lines: String = (1..=40).map(|n| format!("- finding {n}\n")).collect();
        let verdict = |name: &str, body: &str| {
            let p = td.join(name);
            std::fs::write(&p, body).unwrap();
            forge_body_fold_verdict(
                &format!("gh issue comment 5 --body-file {}", p.display()),
                &td,
            )
        };
        // Only fold is the signature block: still unfolded.
        let only_sig = format!("{EXPANDER}\n{lines}");
        assert_eq!(verdict("a.md", &only_sig).0, "unfolded");
        assert_eq!(verdict("a.md", &only_sig).1, 40);
        // A second, content fold passes.
        let folded = format!(
            "{EXPANDER}\n**What this post is:** x.\n\n<details>\n<summary><b>1. Evidence</b></summary>\n\n{lines}</details>\n"
        );
        assert_eq!(verdict("b.md", &folded).0, "ok");
        // PR form: opener, signature block, then content fold.
        let pr = format!(
            "Short opener.\n\n{EXPANDER}\n<details>\n<summary>Details</summary>\n\n{lines}</details>\n"
        );
        assert_eq!(verdict("c.md", &pr).0, "ok");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn body_is_signed_tolerates_markdown_emphasis() {
        let td = scratch("signature-markdown");
        assert!(body_is_signed(
            "_Jon's Codex (main thread, GPT-5.6-sol) speaking from the XMLUI project (github.com/xmlui-org/xmlui):_",
            &td
        ));
        assert!(body_is_signed(
            "> **Jon's Claude (subagent, Opus 5) speaking from the Bram project (github.com/judell/bram):**",
            &td
        ));
        assert!(!body_is_signed(
            "Bram side — a correction to my green light.",
            &td
        ));
        assert!(!body_is_signed("", &td));
        let _ = std::fs::remove_dir_all(&td);
    }

    // issue-484-details-summary-prs: a human opener above the fold, the
    // signature as the first <details> block's <summary>.
    #[test]
    fn details_summary_body_is_signed_by_its_summary() {
        let td = git_scratch(
            "signature-details-summary",
            "https://github.com/judell/bram.git",
        );
        let sig = "Jon's Claude (Bram 0.8.5, main thread, Opus 5.5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):";
        let wrong = "Jon's Claude (main thread, Opus 5.5) speaking from the Bram project (github.com/xmlui-org/xmlui):";
        let opener = "Lets Bram file PRs with a human opener and the agent's text folded.\n\n";

        // One line, and split across lines.
        let one = format!("{opener}<details><summary>{sig}</summary>\n\nThe hook.\n</details>\n");
        let split =
            format!("{opener}<details>\n  <summary>{sig}</summary>\n\nThe hook.\n</details>\n");
        assert!(body_is_signed(&one, &td));
        assert!(body_is_signed(&split, &td));
        assert_eq!(
            parse_body_signature(&split).map(|(s, _)| s.locator),
            Some("github.com/judell/bram")
        );

        // A wrong locator in the summary is refused, as on a top line.
        let wrong_repo = format!("{opener}<details><summary>{wrong}</summary>\n\nx\n</details>");
        assert!(!body_is_signed(&wrong_repo, &td));

        // A summary that isn't a signature is refused.
        let model_only =
            format!("{opener}<details><summary>Claude Opus 5.5</summary>\n\nx\n</details>");
        assert!(!body_is_signed(&model_only, &td));

        // An opener over the cap is refused.
        let long = format!(
            "{}\n\n<details><summary>{sig}</summary>\n\nx\n</details>",
            "word ".repeat(DETAILS_SUMMARY_OPENER_MAX / 4)
        );
        assert!(!body_is_signed(&long, &td));

        // The plain top-line form is unchanged, and wins when present.
        assert!(body_is_signed(&format!("{sig}\n\nBody."), &td));
        let both = format!("{wrong}\n\n<details><summary>{sig}</summary>\n</details>");
        assert!(!body_is_signed(&both, &td));
        let _ = std::fs::remove_dir_all(&td);
    }

    // forge-body-fold-enforced: a long forge body with no <details> fold is
    // refused; a fold, a short body, or the details-summary form passes.
    #[test]
    fn long_forge_body_must_fold() {
        let td = scratch("forge-body-fold");
        let sig = "Jon's Claude (main thread, Opus 5.5) speaking from the Bram project (github.com/judell/bram):";
        let lines: String = (1..=40).map(|n| format!("- finding {n}\n")).collect();
        let write = |name: &str, body: &str| {
            let p = td.join(name);
            std::fs::write(&p, body).unwrap();
            format!("gh issue comment 5 --body-file {}", p.display())
        };
        let verdict = |cmd: &str| forge_body_fold_verdict(cmd, &td);

        // Long, unfolded: 40 non-blank lines after the signature.
        let long = format!("{sig}\n\n{lines}");
        assert_eq!(
            verdict(&write("long.md", &long)),
            ("unfolded", 40, long[sig.len()..].trim().chars().count())
        );

        // The same body with one fold passes.
        let folded = format!(
            "{sig}\n\n**What this post is:** x.\n\n<details>\n<summary><b>1. Evidence</b></summary>\n\n{lines}</details>\n"
        );
        assert_eq!(verdict(&write("folded.md", &folded)).0, "ok");

        // Short, unfolded passes; the signature line itself is not counted.
        let short_lines: String = (1..=FORGE_BODY_UNFOLDED_MAX_LINES)
            .map(|n| format!("line {n}\n"))
            .collect();
        let short = format!("{sig}\n\n{short_lines}");
        assert_eq!(
            verdict(&write("short.md", &short)),
            (
                "ok",
                FORGE_BODY_UNFOLDED_MAX_LINES,
                short[sig.len()..].trim().chars().count()
            )
        );

        // Few lines but over the character limit is long too.
        let wide = format!(
            "{sig}\n\n{}",
            "word ".repeat(FORGE_BODY_UNFOLDED_MAX_CHARS / 4)
        );
        assert_eq!(verdict(&write("wide.md", &wide)).0, "unfolded");

        // The details-summary PR form: a short opener, the signature as the
        // <summary>, everything else folded.
        let pr = format!(
            "Lets Bram file PRs with a human opener.\n\n<details>\n<summary>{sig}</summary>\n\n{lines}</details>\n"
        );
        std::fs::write(td.join("pr.md"), &pr).unwrap();
        let pr_cmd = format!(
            "gh pr create --title t --body-file {}",
            td.join("pr.md").display()
        );
        assert_eq!(verdict(&pr_cmd).0, "ok");

        // Not a body-bearing forge write: no check.
        assert_eq!(verdict("gh issue view 5").0, "skip");
        assert_eq!(verdict("gh issue close 5").0, "skip");
        assert_eq!(verdict("gh issue edit 5 --title t").0, "skip");
        assert_eq!(
            verdict(&format!("cat {}", td.join("long.md").display())).0,
            "skip"
        );
        // Gists and snippets carry file content, not a post.
        assert_eq!(
            verdict(&format!("gh gist create {}", td.join("long.md").display())).0,
            "skip"
        );

        // The deny site: the traced reason and the agent-facing body.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": write("long.md", &long)},
            "cwd": "/",
        }));
        assert_eq!(v.reason, "long-forge-body-unfolded");
        let body = body_of(&v);
        assert!(body.contains("40 non-blank lines"), "{body}");
        assert!(body.contains("limits: 30 lines, 2500 characters"), "{body}");
        assert!(body.contains("**What this post is:**"), "{body}");
        assert!(
            body.contains("§Forge posts in details-summary form"),
            "{body}"
        );
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": write("folded.md", &folded)},
            "cwd": "/",
        }));
        assert_ne!(v.reason, "long-forge-body-unfolded");
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn repository_qualified_signatures_cover_gist_api_and_origin_match() {
        let td = git_scratch(
            "signature-origin",
            "git@gitlab.com:group/subgroup/project.git",
        );

        let signed = "Jon's Codex (main thread, GPT-5.6-sol) speaking from the Bram project (gitlab.com/group/subgroup/project):\n\nBody.";
        let wrong_repo = "Jon's Codex (main thread, GPT-5.6-sol) speaking from the Bram project (github.com/judell/bram):\n\nBody.";
        let old_form = "Jon's Codex speaking from the Bram project:\n\nBody.";
        assert_eq!(
            expected_repo_locator(&td),
            Some("gitlab.com/group/subgroup/project".to_string())
        );
        assert!(body_is_signed(signed, &td));
        assert!(!body_is_signed(wrong_repo, &td));
        assert!(!body_is_signed(old_form, &td));
        assert_eq!(
            normalize_repo_locator("https://GitLab.com/group/subgroup/project.git\n"),
            Some("gitlab.com/group/subgroup/project".to_string())
        );

        let gist_body = td.join("gist.md");
        std::fs::write(&gist_body, signed).unwrap();
        assert_eq!(
            crossboundary_signature_verdict(
                &format!(
                    "gh gist edit deadbeef --filename gist.md {}",
                    gist_body.display()
                ),
                &td
            ),
            ("signed", "positional-body-file")
        );
        assert_eq!(
            crossboundary_signature_verdict(
                &format!(
                    "gh api --method POST gists/deadbeef/comments -f \"body={}\"",
                    signed.replace('\n', "\\n")
                ),
                &td
            ),
            ("signed", "api-body-field")
        );
        assert_eq!(
            crossboundary_signature_verdict(
                "gh gist edit deadbeef --filename gist.md missing.md",
                &td
            ),
            ("unparsed", "positional-body-file-unreadable")
        );
        let _ = std::fs::remove_dir_all(&td);
    }

    // --- mcp_candidate_paths (judell/bram#384) -------------------------------
    //
    // Replaces the retired `mcp_path_extraction` test, which pinned
    // `MCP_PATH_KEYS`'s top-level-only, thirteen-key extraction -- exactly
    // the enumeration this item replaces with a structural walk. `norm`
    // below is `codex_normalize_target`, reused here only because it joins
    // relative strings against an explicit root instead of the process cwd
    // (unlike the Claude arm's `normalize_target`), which is what lets this
    // test use plain relative strings instead of every candidate needing to
    // be spelled out as an absolute path under `root`.

    #[test]
    fn mcp_candidate_paths_structural() {
        let root = scratch("mcp-candidates");
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join("app/x.xmlui"), "").unwrap();
        let norm = |s: &str| codex_normalize_target(&root, &root, s);
        let empty: Vec<String> = Vec::new();

        // Found via a key MCP_PATH_KEYS always recognized (existing file).
        assert_eq!(
            mcp_candidate_paths(&serde_json::json!({"path": "app/x.xmlui"}), &root, norm),
            vec!["app/x.xmlui".to_string()]
        );

        // Found via a key MCP_PATH_KEYS never knew about, nested one level
        // inside an object -- the structural fix's whole point (the #6 synth
        // case in the item: an "output_path"-shaped write tool).
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"options": {"output_path": "app/x.xmlui"}}),
                &root,
                norm
            ),
            vec!["app/x.xmlui".to_string()]
        );

        // Found nested inside an array of objects.
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"edits": [{"path": "app/x.xmlui", "oldText": "a"}]}),
                &root,
                norm
            ),
            vec!["app/x.xmlui".to_string()]
        );

        // Prose containing a path-shaped substring is NOT a candidate: the
        // whole string is resolved as one path, never a substring, and this
        // one has spaces (the over-matching guard's primary target).
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"body": "see app/x.xmlui for details"}),
                &root,
                norm
            ),
            empty
        );

        // A bare, slash-free token that does not exist is NOT a candidate:
        // its filesystem parent (the project root) always exists, so
        // without this narrowing almost any short connector field (an
        // email address, an id, a one-word title) would qualify as
        // "creatable" purely by not yet being a file. This is what keeps
        // realistic Gmail/Calendar/Drive args from becoming false
        // positives again under the new design.
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"to": "someone@example.com"}),
                &root,
                norm
            ),
            empty
        );

        // The same shape of bare token IS a candidate once it names
        // something that actually exists -- existence is real evidence
        // about the repository, not an artifact of how many path segments
        // the string happens to have.
        std::fs::write(root.join("NOTES"), "").unwrap();
        assert_eq!(
            mcp_candidate_paths(&serde_json::json!({"summary": "NOTES"}), &root, norm),
            vec!["NOTES".to_string()]
        );

        // A multi-segment string whose parent doesn't exist (a fabricated
        // token, such as a base64 blob that happens to contain a stray
        // '/') is not a candidate: nonsense intermediate directories don't
        // exist either.
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"content": "QUJDREVGRw/f9J3ha+kL=="}),
                &root,
                norm
            ),
            empty
        );

        // A multi-segment path whose parent DOES exist is a creatable
        // candidate even though the file itself doesn't exist yet -- the
        // legitimate file-creation case the parent test exists to admit.
        assert_eq!(
            mcp_candidate_paths(
                &serde_json::json!({"output_path": "app/new.txt"}),
                &root,
                norm
            ),
            vec!["app/new.txt".to_string()]
        );

        // Non-object top-level input: still scanned (the bare top-level
        // string), filtered out here for the same reason as the bare-token
        // case above.
        assert_eq!(
            mcp_candidate_paths(&serde_json::json!("not-a-dict"), &root, norm),
            empty
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    // --- subagent lifecycle gate ---------------------------------------------

    #[test]
    fn subagent_lifecycle_gate_keys_on_agent_id() {
        let lifecycle_cmd = "curl -4 -sS -X POST -H \"Content-Type: application/json\" \
             --data @/tmp/body.json http://127.0.0.1:61455/__worklist/mutate";
        assert!(subagent_lifecycle_denied(lifecycle_cmd, "b1iz1vf6f"));
        assert!(!subagent_lifecycle_denied(lifecycle_cmd, ""));
        assert!(!subagent_lifecycle_denied(lifecycle_cmd, "   "));
        assert!(!subagent_lifecycle_denied("git status", "b1iz1vf6f"));
        // A subagent transcript path in the agent_id slot must not deny.
        assert!(!subagent_lifecycle_denied(
            "git status",
            "/tmp/subagents/agent-1.jsonl"
        ));
    }

    // --- subagent worklist-write gate ----------------------------------------

    #[test]
    fn subagent_worklist_write_gate() {
        assert!(subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            Some(WORKLIST_REL),
            "b1iz1vf6f"
        ));
        assert!(subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            Some(".bram/worklist-drafts/some-item.md"),
            "b1iz1vf6f"
        ));
        assert!(!subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            Some(WORKLIST_REL),
            ""
        ));
        assert!(!subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            None,
            ""
        ));
        assert!(!subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            Some(WORKLIST_REL),
            "   "
        ));
        assert!(!subagent_worklist_write_denied(
            Path::new("/nonexistent-issue-469"),
            Some("app/tools/Main.xmlui"),
            "b1iz1vf6f"
        ));
    }

    #[test]
    fn issue_309_worktree_coverage_mapping() {
        let covered: HashSet<String> = ["app/x.txt", "components"]
            .into_iter()
            .map(str::to_string)
            .collect();

        assert_eq!(
            coverage_verdict(&covered, ".claude/worktrees/agent-a/app/x.txt"),
            (true, Some("agent-a"))
        );
        // #295 directory-entry coverage is evaluated after #309 mapping.
        assert_eq!(
            coverage_verdict(
                &covered,
                ".claude/worktrees/agent-a/components/nested/y.xmlui"
            ),
            (true, Some("agent-a"))
        );
        assert_eq!(
            coverage_verdict(&covered, ".claude/worktrees/agent-a/app/y.txt"),
            (false, Some("agent-a"))
        );

        let claude_hook: HashSet<String> = [".claude/hooks/guard.py"]
            .into_iter()
            .map(str::to_string)
            .collect();
        assert_eq!(
            coverage_verdict(&claude_hook, ".claude/hooks/guard.py"),
            (true, None)
        );
        assert_eq!(
            coverage_verdict(&covered, "scratch/.claude/worktrees/agent-a/app/x.txt"),
            (false, None)
        );
    }

    // --- cross-root direct-edit bypass ---------------------------------------

    fn write_auth(root: &Path, kind: &str, paths: &[&str], age_ms: f64) {
        let rec = serde_json::json!({
            "kind": kind,
            "paths": paths,
            "issuedAtMs": now_ms() - age_ms,
        });
        std::fs::write(root.join(DIRECT_EDIT_REL), rec.to_string()).unwrap();
    }

    fn clear_auth(root: &Path) {
        let _ = std::fs::remove_file(root.join(DIRECT_EDIT_REL));
    }

    #[test]
    fn cross_root_bypass_consults_both_roots() {
        let base = scratch("crossroot");
        let target_root = base.join("target-project");
        let session_root = base.join("session-project");
        crate::guard_policy::test_make_state_dir(&target_root).unwrap();
        crate::guard_policy::test_make_state_dir(&session_root).unwrap();

        // resolve_session_root walks up to the marker, and fails quietly.
        std::fs::write(session_root.join(AUTH_REL), "{}").unwrap();
        assert_eq!(
            resolve_session_root(&serde_json::json!({"cwd": session_root.to_string_lossy()})),
            Some(abspath_of(&session_root))
        );
        assert_eq!(
            resolve_session_root(&serde_json::json!({
                "cwd": session_root.join("nested").join("dir").to_string_lossy()
            })),
            Some(abspath_of(&session_root))
        );
        assert_eq!(
            resolve_session_root(&serde_json::json!({"cwd": base.to_string_lossy()})),
            None
        );
        assert_eq!(resolve_session_root(&serde_json::json!({})), None);
        assert_eq!(resolve_session_root(&serde_json::json!({"cwd": 123})), None);

        // (a) target root only -> matched via target, session never consulted.
        write_auth(&target_root, "direct-edit", &["*"], 0.0);
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&session_root)),
            (true, Some("target"), "ok", None)
        );
        assert!(fresh_bypass(&target_root, "some/file.txt"));
        clear_auth(&target_root);

        // (b) session root only -> matched via session.
        write_auth(&session_root, "direct-edit", &["*"], 0.0);
        assert!(!fresh_bypass(&target_root, "some/file.txt"));
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&session_root)),
            (true, Some("session"), "absent", Some("ok"))
        );
        clear_auth(&session_root);

        // (c) neither -> both lookups run, both absent.
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&session_root)),
            (false, None, "absent", Some("absent"))
        );

        // (d) stale in the session root -> named as stale, not a false ok.
        write_auth(
            &session_root,
            "direct-edit",
            &["*"],
            BYPASS_TTL_MS + 60_000.0,
        );
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&session_root)),
            (false, None, "absent", Some("stale"))
        );
        clear_auth(&session_root);

        // (e) session root == target root -> the second lookup never runs.
        write_auth(&target_root, "direct-edit", &["*"], 0.0);
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&target_root)),
            (true, Some("target"), "ok", None)
        );
        clear_auth(&target_root);
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", Some(&target_root)),
            (false, None, "absent", None)
        );

        // No session root at all -> single lookup.
        assert_eq!(
            cross_root_bypass_verdict(&target_root, "some/file.txt", None),
            (false, None, "absent", None)
        );

        // A grant that names paths covers only those.
        write_auth(&target_root, "direct-edit", &["app/x.txt"], 0.0);
        assert!(fresh_bypass(&target_root, "app/x.txt"));
        assert!(!fresh_bypass(&target_root, "app/y.txt"));
        let _ = std::fs::remove_dir_all(&base);
    }

    // --- pipeline-level checks -----------------------------------------------

    #[test]
    fn wrong_provider_returns_none() {
        let payload = serde_json::json!({"tool_name": "Bash"});
        assert!(shadow_worklist_decision("gemini-rs", &payload).is_none());
        assert!(shadow_worklist_decision("claude-rs", &payload).is_some());
        assert!(shadow_worklist_decision("codex-rs", &payload).is_some());
    }

    // unowned-lines-postmortem-fixes: a stdin script through a heredoc is
    // inspected like `python -c` / `node -e`.
    #[test]
    fn interpreter_heredoc_writes_classify_as_writes() {
        // The 2026-10-09 06:09:03Z command's shape: quote-masking hid 'w'.
        let incident = "python3 - <<'EOF'\np='/x/helpers.js'\ns=open(p).read()\nopen(p,'w').write(s)\nEOF\nnode --check helpers.js";
        assert!(interpreter_heredoc_writes(incident));
        assert_eq!(
            write_patterns_token(incident, SkipPattern::None).as_deref(),
            Some("interpreter heredoc")
        );
        assert!(interpreter_heredoc_writes(
            "python3 -I - <<'EOF'\nimport os\nos.replace('a','b')\nEOF"
        ));
        assert!(interpreter_heredoc_writes(
            "cd x && python3.12 - <<EOF\nshutil.copy('a','b')\nEOF"
        ));
        assert!(interpreter_heredoc_writes(
            "node - <<'JS'\nrequire('fs').writeFileSync('a','b')\nJS"
        ));
        // Unquoted tag: the shell expands the body, so `$` is conservative.
        assert!(interpreter_heredoc_writes(
            "python3 - <<EOF\nprint(\"$HOME\")\nEOF"
        ));
    }

    #[test]
    fn interpreter_heredoc_reads_stay_reads() {
        let read = "python3 -I - <<'EOF'\nimport json,sys\nprint(len(sys.argv))\nEOF";
        assert!(!interpreter_heredoc_writes(read));
        assert_eq!(write_patterns_token(read, SkipPattern::None), None);
        // A script FILE reading heredoc data is not a stdin script.
        assert!(!interpreter_heredoc_writes(
            "python3 tool.py <<'EOF'\nopen(x,'w')\nEOF"
        ));
        // Not an interpreter at all.
        assert!(!interpreter_heredoc_writes("cat <<'EOF'\nopen(x,'w')\nEOF"));
        assert_eq!(heredoc_interpreter("pythonista -"), None);
        assert_eq!(heredoc_interpreter("/usr/bin/python3 -I -"), Some("python"));
    }

    #[test]
    fn bash_read_only_pipeline_allows() {
        let v = claude_decide(serde_json::json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": "ls -la"},
            "cwd": "/",
        }));
        assert_eq!(v.decision, "allow");
        assert_eq!(v.reason, "bash-read-only");
    }

    #[test]
    fn gh_body_at_antipattern_denies() {
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body @body.md"},
            "cwd": "/",
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "gh-body-at-antipattern")
        );
        assert!(gh_body_at_match("gh issue comment 5 --body \"x\"").is_none());
    }

    #[test]
    fn write_edit_pipeline_covers_worklist_surfaces() {
        let root = scratch("we");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();

        // A lifecycle path is implicitly authorized.
        let inflight = root.join(".bram/.inflight-claim.json");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": inflight.to_string_lossy(), "content": "{}"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "bram-lifecycle-channel")
        );

        // An uncovered project file is denied and the root is named.
        let target = root.join("app/x.txt");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": target.to_string_lossy(), "content": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "deny");
        assert_eq!(v.target, "app/x.txt");
        assert!(
            v.reason.starts_with("no-coverage-no-opt-out:root="),
            "reason: {}",
            v.reason
        );

        // Covered by a proposed item -> allowed.
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({
                "version": 1,
                "items": [{"id": "i1", "status": "proposed", "files": ["app/x.txt"]}]
            })
            .to_string(),
        )
        .unwrap();
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": target.to_string_lossy(), "content": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "covered-by-worklist-item")
        );

        // A stale version bump on worklist.json itself is denied.
        let wl = root.join(WORKLIST_REL);
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": serde_json::json!({
                    "version": 1,
                    "items": [
                        {"id": "i1", "status": "proposed", "files": ["app/x.txt"]},
                        {"id": "i2", "status": "proposed", "files": ["app/y.txt"]}
                    ]
                }).to_string(),
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "stale-worklist-version")
        );

        // A correct bump authors cleanly.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": serde_json::json!({
                    "version": 2,
                    "items": [
                        {"id": "i1", "status": "proposed", "files": ["app/x.txt"]},
                        {"id": "i2", "status": "proposed", "files": ["app/y.txt"]}
                    ]
                }).to_string(),
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "worklist-author")
        );

        // Removing an item is a mechanical change.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": serde_json::json!({"version": 2, "items": []}).to_string(),
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "mechanical-worklist-change")
        );

        // Inline prose on a proposed item is denied.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": serde_json::json!({
                    "version": 2,
                    "items": [
                        {"id": "i1", "status": "proposed", "files": ["app/x.txt"], "before": "x"}
                    ]
                }).to_string(),
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "worklist-inline-prose")
        );

        // `resources/` is an ordinary project folder.
        let legacy = root.join("resources/worklist.json"); // state-dir: literal ok (the retired name, under test)
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": legacy.to_string_lossy(), "content": "{}"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "deny");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn issue_309_claude_worktree_pipeline_maps_only_coverage() {
        let root = scratch("worktree-claude");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({
                "version": 1,
                "items": [{
                    "id": "i1",
                    "status": "proposed",
                    "files": ["app/x.txt", "components"]
                }]
            })
            .to_string(),
        )
        .unwrap();

        let covered = root.join(".claude/worktrees/agent-a/app/x.txt");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": covered.to_string_lossy(), "content": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "covered-by-worklist-item")
        );
        assert_eq!(v.target, ".claude/worktrees/agent-a/app/x.txt");

        let covered_dir = root.join(".claude/worktrees/agent-a/components/nested/y.xmlui");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": covered_dir.to_string_lossy(), "content": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "covered-by-worklist-item")
        );

        let uncovered = root.join(".claude/worktrees/agent-a/app/y.txt");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": uncovered.to_string_lossy(), "content": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason
                .starts_with("no-coverage-no-opt-out:worktree=agent-a:root="),
            "reason: {}",
            v.reason
        );
        assert_eq!(v.target, ".claude/worktrees/agent-a/app/y.txt");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn mcp_pipeline_branches() {
        let root = scratch("mcp");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();

        let v = claude_decide(serde_json::json!({
            "tool_name": "mcp__filesystem__read_text_file",
            "tool_input": {"path": "a"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "mcp-read-only")
        );

        // judell/bram#384: "contents" is a genuinely unrecognized key (it was
        // never in the old MCP_PATH_KEYS list either), and its value "x" is a
        // bare, slash-free token that resolves to zero structural candidates
        // -- so this is now the accepted residual (allow + observe-only
        // trace), not a fail-closed deny. Previously this asserted
        // ("deny", "mcp-unrecognized-input"); the design deliberately
        // inverts this case, so the assertion changes with it.
        let v = claude_decide(serde_json::json!({
            "tool_name": "mcp__filesystem__write_file",
            "tool_input": {"contents": "x"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "mcp-no-candidate-paths")
        );
        let events = std::fs::read_to_string(root.join(".bram/bram-traces/hook-events.log"))
            .unwrap_or_default();
        assert!(
            events.contains("mcp-write-verb-no-candidate-paths")
                && events.contains("mcp__filesystem__write_file"),
            "events: {events}"
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "mcp__filesystem__write_file",
            "tool_input": {"path": root.join(WORKLIST_REL).to_string_lossy()},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "mcp-worklist-write")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn helpers_match_the_python_predicates() {
        assert!(is_lifecycle_path(
            Path::new("/nonexistent-issue-469"),
            ".bram/.bram-port"
        ));
        assert!(is_lifecycle_path(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-drafts/x.md"
        ));
        assert!(!is_lifecycle_path(Path::new("/nonexistent-issue-469"), ""));
        assert!(!is_lifecycle_path(
            Path::new("/nonexistent-issue-469"),
            "app/tools/Main.xmlui"
        ));
        assert!(is_worklist_draft(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-drafts/x.md"
        ));
        assert!(!is_worklist_draft(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-drafts/sub/x.md"
        ));
        assert!(!is_worklist_draft(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-drafts/x.json"
        ));
        assert!(push_cmd("git push"));
        assert!(push_cmd("git -C /tmp/repo push origin main"));
        assert!(push_cmd("git commit -m x && git push"));
        assert!(!push_cmd("pushd /tmp"));
        assert_eq!(worklist_version_from_text("{\"version\": 3}"), (true, 3));
        assert_eq!(worklist_version_from_text("{}"), (false, 0));
        assert_eq!(worklist_version_from_text("nope"), (false, 0));
        assert_eq!(
            full_shas("see 0123456789abcdef0123456789abcdef01234567 here"),
            vec!["0123456789abcdef0123456789abcdef01234567"]
        );
        assert!(full_shas("deadbeef").is_empty());
    }

    // --- deny messages -------------------------------------------------------
    //
    // `body_of` strips the `[worklist-guard] …` header, line 1 of every
    // message.

    fn claude_decide(payload: Value) -> ShadowVerdict {
        shadow_worklist_decision("claude-rs", &payload).unwrap()
    }

    fn body_of(v: &ShadowVerdict) -> &str {
        v.message
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or("")
    }

    fn header_of(v: &ShadowVerdict) -> &str {
        v.message.split('\n').next().unwrap_or("")
    }

    fn managed_claude(name: &str) -> PathBuf {
        let root = scratch(name);
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        root
    }

    #[test]
    fn message_parity_no_coverage_write() {
        // The session-root leg is skipped: cwd resolves to the same root.
        let root = managed_claude("msg-no-coverage");
        std::fs::write(root.join("app/x.txt"), "hello").unwrap();
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": root.join("app/x.txt").to_string_lossy(),
                "content": "new",
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "deny");
        let expected = format!(
            "Blocked: writing to app/x.txt requires a proposed or applied item in .bram/worklist.json that covers this path, or a direct edit the user has authorized.\n  - Propose the change: write .bram/worklist-drafts/<id>.md (`# Before`, then `# After`), then add an item to .bram/worklist.json with an `id`, status \"proposed\" and \"app/x.txt\" in its `files`. Ask the user to click Start on it in the Worklist tab, and retry when the `approved:` turn arrives.\n  - If the user asks how to skip the Worklist: they end their message with \"just do it\", or send it with ⌘Enter (Ctrl+Enter on Windows and Linux).\nresolved_project_root={root} (marker: .bram/.worklist-authorization.json; if this is not the repo root, a stray marker file captured this subtree — remove that .bram/.worklist-authorization.json)",
            root = root.display()
        );
        assert_eq!(body_of(&v), expected);
        // The header is `_trace_hook`'s stderr diagnostic: Write/Edit denials
        // pass no cwd, so it carries the guard process's own.
        assert_eq!(
            header_of(&v),
            format!(
                "[worklist-guard] tool=Write target=app/x.txt cwd={} decision=deny reason=no-coverage-no-opt-out:root={}",
                process_cwd(),
                root.display()
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_no_coverage_worktree_line() {
        // The worktree marker paragraph, appended before
        // the resolved_project_root line (#309).
        let root = managed_claude("msg-worktree");
        let target = root.join(".claude/worktrees/agent-a/app/x.txt");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::write(&target, "hello").unwrap();
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": target.to_string_lossy(), "content": "new"},
            "cwd": root.to_string_lossy(),
        }));
        assert!(body_of(&v).contains(
            "\nworktree=agent-a (coverage checked against the corresponding real-tree path; this denial is still authoritative)\nresolved_project_root="
        ), "body: {}", body_of(&v));
        assert!(v.reason.contains(":worktree=agent-a:root="), "{}", v.reason);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn paused_claude(name: &str, enforcement: &str) -> PathBuf {
        let root = managed_claude(name);
        std::fs::write(
            root.join(".bram.json"),
            format!("{{\"worklist\":{{\"enforcement\":\"{}\"}}}}", enforcement),
        )
        .unwrap();
        root
    }

    fn write_uncovered(root: &Path) -> ShadowVerdict {
        claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": root.join("app/x.txt").to_string_lossy(),
                "content": "new",
            },
            "cwd": root.to_string_lossy(),
        }))
    }

    #[test]
    fn enforcement_paused_allows_uncovered_write() {
        let root = paused_claude("enf-paused", "paused");
        let v = write_uncovered(&root);
        assert_eq!(v.decision, "allow");
        assert!(
            v.reason.starts_with("enforcement-paused:no-coverage"),
            "{}",
            v.reason
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_paused_in_bram_settings_only() {
        let root = managed_claude("enf-settings-only");
        std::fs::write(
            root.join(".bram/settings.json"),
            r#"{"worklist":{"enforcement":"paused"},"ui":{}}"#,
        )
        .unwrap();
        let v = write_uncovered(&root);
        assert_eq!(v.decision, "allow");
        assert!(
            v.reason.starts_with("enforcement-paused:no-coverage"),
            "{}",
            v.reason
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_settings_on_wins_over_root_paused() {
        let root = paused_claude("enf-settings-on", "paused");
        std::fs::write(
            root.join(".bram/settings.json"),
            r#"{"worklist":{"enforcement":"on"}}"#,
        )
        .unwrap();
        let v = write_uncovered(&root);
        assert_eq!(v.decision, "deny");
        assert!(v.reason.starts_with("no-coverage"), "{}", v.reason);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_settings_without_key_falls_through_to_root() {
        let root = paused_claude("enf-settings-nokey", "paused");
        std::fs::write(root.join(".bram/settings.json"), r#"{"ui":{}}"#).unwrap();
        let v = write_uncovered(&root);
        assert_eq!(v.decision, "allow");
        assert!(
            v.reason.starts_with("enforcement-paused:no-coverage"),
            "{}",
            v.reason
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_unmarked_dot_bram_settings_ignored() {
        let root = managed_claude("enf-unmarked");
        std::fs::remove_file(root.join(".bram/.gitignore")).unwrap();
        std::fs::write(
            root.join(".bram/settings.json"),
            r#"{"worklist":{"enforcement":"paused"}}"#,
        )
        .unwrap();
        assert!(!claude_enforcement_paused(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_on_still_denies_uncovered_write() {
        let root = paused_claude("enf-on", "on");
        let v = write_uncovered(&root);
        assert_eq!(v.decision, "deny");
        assert!(v.reason.starts_with("no-coverage"), "{}", v.reason);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_paused_keeps_non_coverage_denies() {
        let root = paused_claude("enf-paused-other", "paused");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body @body.md"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "gh-body-at-antipattern")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn enforcement_paused_allows_bash_write_no_coverage() {
        let root = paused_claude("enf-paused-bash", "paused");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "rm stale.txt"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "allow");
        assert!(
            v.reason
                .starts_with("enforcement-paused:bash-write-no-coverage"),
            "{}",
            v.reason
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_bash_write_no_coverage() {
        // The push bullet (judell/bram#283) rides on push_cmd only.
        let root = managed_claude("msg-bash-coverage");
        let base = "Bash blocked: this command writes to the filesystem or performs a sensitive side effect, and .bram/worklist.json has no proposed or applied items covering active work.\n  - Propose the work in the Worklist first, ask the user to click Start on it in the Worklist tab, and retry when the `approved:` turn arrives.\n  - If the user asks how to skip the Worklist: they end their message with \"just do it\", or send it with ⌘Enter (Ctrl+Enter on Windows and Linux).";
        let root_line = format!(
            "\nresolved_project_root={} (marker: .bram/.worklist-authorization.json; if this is not the repo root, a stray marker file captured this subtree — remove that .bram/.worklist-authorization.json)",
            root.display()
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "rm stale.txt"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.decision, "deny");
        assert_eq!(body_of(&v), format!("{}{}", base, root_line));
        // Bash denials DO pass cwd to _trace_hook, and the trace target is the
        // 200-char command preview rather than the breadcrumb's `-`.
        assert_eq!(
            header_of(&v),
            format!(
                "[worklist-guard] tool=Bash target=rm stale.txt cwd={root} decision=deny reason=bash-write-no-coverage:token=rm:root={root}",
                root = root.display()
            )
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "git push origin main"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            body_of(&v),
            format!(
                "{}{}\n  - This looks like a push. The user can click Push in the Commits tab; an agent push is allowed only in the 10-minute window after a gate commit (see judell/bram#283).",
                base, root_line
            )
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_stale_worklist_version() {
        // Both `detail` arms.
        let root = managed_claude("msg-stale-version");
        let wl = root.join(WORKLIST_REL);
        std::fs::write(&wl, r#"{"version":1,"items":[]}"#).unwrap();

        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": r#"{"version":1,"items":[]}"#,
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "stale-worklist-version");
        assert_eq!(
            body_of(&v),
            "Blocked: stale base on .bram/worklist.json. You set version=1, but on-disk version is 1. Expected version=2.\n  - Re-read .bram/worklist.json, base your edit on the current contents, and include the bumped version field on the write. This guards against concurrent-writer races between your propose / Edit and other agents or the /__worklist/mutate route."
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {"file_path": wl.to_string_lossy(), "content": r#"{"items":[]}"#},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(
            body_of(&v),
            "Blocked: stale base on .bram/worklist.json. Your write is missing the `version` field. On-disk version is 1; the new content must set version=2.\n  - Re-read .bram/worklist.json, base your edit on the current contents, and include the bumped version field on the write. This guards against concurrent-writer races between your propose / Edit and other agents or the /__worklist/mutate route."
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_inline_prose() {
        // Including the `<no-id>` label for an item with no usable id.
        let root = managed_claude("msg-inline-prose");
        let wl = root.join(WORKLIST_REL);
        std::fs::write(&wl, r#"{"version":1,"items":[]}"#).unwrap();
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": r#"{"version":2,"items":[{"id":"a","status":"proposed","before":"x"},{"status":"proposed","after":"y"}]}"#,
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "worklist-inline-prose");
        let body = body_of(&v);
        for part in [
            "  - item a: file (or non-empty files array), inline `before` (move to",
            "  - item <no-id>: id, file (or non-empty files array), inline `after` (move to",
            "Write the draft file first",
        ] {
            assert!(body.contains(part), "{part}: {body}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_mechanical_worklist_change() {
        // With both the Removed and Status-changes detail lines present.
        let root = managed_claude("msg-mechanical");
        let wl = root.join(WORKLIST_REL);
        std::fs::write(
            &wl,
            r#"{"version":1,"items":[{"id":"a","status":"proposed"},{"id":"b","status":"proposed"}]}"#,
        )
        .unwrap();
        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "tool_input": {
                "file_path": wl.to_string_lossy(),
                "content": r#"{"version":2,"items":[{"id":"b","status":"applied"}]}"#,
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "mechanical-worklist-change");
        assert_eq!(
            body_of(&v),
            "Blocked: mechanical worklist state changes must go through `POST /__worklist/mutate`, not a direct edit to `.bram/worklist.json`.\n  - Direct worklist edits are for proposing items or refining their prose during iterate.\n  - Use mutate for `prune` and `advance` after a verified `drop:` / `approved:` turn.\n  - Removed item ids: \"a\" (status=proposed)\n  - Status changes: \"b\" (proposed->applied)\n  - Example: curl -4 -sS -X POST -d '{\"op\":\"prune\",\"ids\":[\"item-id\"]}' http://127.0.0.1:$(cat .bram/.bram-port)/__worklist/mutate"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // guard-checks-the-signature-version: this is the test that matters, and it
    // is deliberately at the DENY SITE rather than at signature_version_verdict.
    // xmlui-org/xmlui-mcp#33 is this project's standing lesson: the
    // subagent-lifecycle check was tested at the wrong layer, keyed on a field
    // its payloads never carried, and was therefore inert from the day it
    // shipped without a single test failing. An enforcement claim needs a FIRE
    // behind it, not an inspection — so this drives claude_decide end to end and
    // asserts the traced reason and the agent-facing body.
    #[test]
    fn stale_signature_version_is_denied_at_the_deny_site() {
        let current = env!("CARGO_PKG_VERSION");
        let sig = |v: &str| {
            format!(
                "Jon's Claude (Bram {}, main thread, Opus 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):\n\nBody.",
                v
            )
        };

        // The live shape: a version that is real but behind. tau#1 signed
        // "Bram 0.6.7" 10h26m after its own marker said 0.6.8.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": format!("gh issue comment 5 --body \"{}\"", sig("0.0.1-stale"))},
            "cwd": "/",
        }));
        assert_eq!(v.reason, "crossboundary-stale-version:0.0.1-stale");
        let body = body_of(&v);
        assert!(body.contains("0.0.1-stale"), "{body}");
        assert!(body.contains(current), "{body}");
        assert!(body.ends_with(" and retry."), "{body}");

        // The correct version is NOT denied for this reason — proving the
        // tripwire discriminates rather than firing on every signed write.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": format!("gh issue comment 5 --body \"{}\"", sig(current))},
            "cwd": "/",
        }));
        assert_ne!(v.reason, "crossboundary-stale-version");
        assert!(
            !v.reason.starts_with("crossboundary-stale-version"),
            "{}",
            v.reason
        );

        // Absent slot: allowed, so the soft rollout survives.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body \"Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\n\nBody.\""},
            "cwd": "/",
        }));
        assert!(
            !v.reason.starts_with("crossboundary-stale-version"),
            "{}",
            v.reason
        );

        // Unsigned still reports UNSIGNED, not stale — the two denials must not
        // collapse, which is #331's lesson about naming the right failure.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body 'plain unsigned text'"},
            "cwd": "/",
        }));
        assert_eq!(v.reason, "crossboundary-unsigned");
    }

    #[test]
    fn message_parity_crossboundary_unsigned() {
        // The signature deny, and the #176 antipattern, whose `Detected:` tail
        // is trimmed: a whitespace opener is stripped, a `;` / `&&` / `||`
        // opener is not.
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body 'plain unsigned text'"},
            "cwd": "/",
        }));
        assert_eq!(v.reason, "crossboundary-unsigned");
        assert_eq!(
            body_of(&v),
            "This agent-authored forge artifact lacks the full repository-qualified signature.\nSign it with this expander, first in the body or right after a short opener:\n<details>\n<summary><owner>'s <Agent> speaking from <origin-host>/<path></summary>\n\n- Bram: v<version>\n- Model: <model>\n- Subagent: none (or the task name)\n- OS: <os>\n- Machine: <hostname -s>\n</details>\nNo origin remote found here; any host/path-shaped locator is accepted.\nThe older one-line form is still accepted.\nSee conventions.md, 'Signing agent-authored forge artifacts' — every artifact, every comment, not just the first in a thread."
        );

        let at = '@';
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": format!("echo hi && gh issue comment 5 --body {at}-")},
            "cwd": "/",
        }));
        assert_eq!(v.reason, "gh-body-at-antipattern");
        assert_eq!(
            body_of(&v),
            format!(
                "gh --body takes a literal string, not stdin or a file reference.\nUse --body-file - (stdin) or --body-file <path> instead.\nDetected: gh issue comment 5 --body {at}-"
            )
        );
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": format!("echo hi;gh issue comment 5 --body {at}x.md")},
            "cwd": "/",
        }));
        // `@\S` consumes exactly one character, so the reported span stops at
        // `@x` — and the `;` opener survives `.strip()`.
        assert_eq!(
            body_of(&v).lines().last().unwrap(),
            format!("Detected: ;gh issue comment 5 --body {at}x")
        );
    }

    #[test]
    fn message_parity_crossboundary_unsigned_names_expected_locator() {
        // issue-365: the deny used to show only the abstract template even
        // when expected_repo_locator(cwd) had computed an exact expectation
        // — the field cost was five blind signature retries in ~/budget. The
        // deny now names the checkout's own origin so there's something to
        // converge on.
        let td = git_scratch(
            "signature-deny-with-origin",
            "https://github.com/judell/budget.git",
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body 'plain unsigned text'"},
            "cwd": td.to_string_lossy(),
        }));
        assert_eq!(v.reason, "crossboundary-unsigned");
        assert!(
            body_of(&v).contains(
                "This checkout's origin is github.com/judell/budget — the signature's locator must be exactly that."
            ),
            "body: {}",
            body_of(&v)
        );
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn message_parity_crossboundary_unsigned_remoteless() {
        // issue-365, the other axis: a genuinely remoteless checkout states
        // the acceptance rule explicitly instead of leaving it implicit.
        let td = scratch("signature-deny-no-origin");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": "gh issue comment 5 --body 'plain unsigned text'"},
            "cwd": td.to_string_lossy(),
        }));
        assert_eq!(v.reason, "crossboundary-unsigned");
        assert!(
            body_of(&v)
                .contains("No origin remote found here; any host/path-shaped locator is accepted."),
            "body: {}",
            body_of(&v)
        );
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn message_parity_subagent_and_mcp_denials() {
        // The Write/Edit wording, with the extra clause; the shorter Bash / MCP
        // wording; and the MCP-only denial.
        let root = managed_claude("msg-subagent");
        let wl = root.join(WORKLIST_REL);
        std::fs::write(&wl, r#"{"version":1,"items":[]}"#).unwrap();

        let v = claude_decide(serde_json::json!({
            "tool_name": "Write",
            "agent_id": "agent-7",
            "tool_input": {"file_path": wl.to_string_lossy(), "content": "{}"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "subagent-worklist-write");
        assert_eq!(
            body_of(&v),
            "Worklist proposals and claim edits (.bram/worklist.json, .bram/worklist-drafts/*) stay in the orchestrator's own turn. A delegated subagent cannot write them directly -- it can widen its own item's coverage, author new items, or edit claim state with no denial. See 'Delegating worklist items to subagents' in conventions.md and judell/bram#287."
        );

        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "agent_id": "agent-7",
            "tool_input": {"command": "echo x > .bram/worklist.json"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "subagent-worklist-write");
        assert_eq!(body_of(&v), SUBAGENT_WORKLIST_WRITE_BODY);

        let v = claude_decide(serde_json::json!({
            "tool_name": "mcp__fs__write_file",
            "tool_input": {"path": wl.to_string_lossy()},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "mcp-worklist-write");
        assert_eq!(
            body_of(&v),
            mcp_worklist_write_body(&root, "mcp__fs__write_file", "claude-rs")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    // codex-patch-subagent-rules: a child (payload carries `agent_id`, shaped
    // like docs/agent-specimens/codex/hooks/PreToolUse.child-edit.json) is
    // refused; the same call from the main session is not.
    fn child_cases(
        provider: &str,
        root: &Path,
        tool: &str,
        input: Value,
    ) -> (ShadowVerdict, ShadowVerdict) {
        let mk = |child: bool| {
            let mut p = serde_json::json!({
                "hook_event_name": "PreToolUse",
                "tool_name": tool,
                "tool_input": input,
                "cwd": root.to_string_lossy(),
            });
            if child {
                p["agent_id"] = "01a29171-1894-7800-8525-f858ee19ccef".into();
            }
            shadow_worklist_decision(provider, &p).unwrap()
        };
        (mk(true), mk(false))
    }

    #[test]
    fn subagent_rules_reach_codex_apply_patch_bash_and_mcp() {
        let root = managed_claude("codex-subagent-rules");
        std::fs::write(root.join(WORKLIST_REL), r#"{"version":1,"items":[]}"#).unwrap();
        let patch = |f: &str| format!("*** Begin Patch\n*** Add File: {f}\n+x\n*** End Patch");
        let lifecycle_body = |v: &ShadowVerdict| v.message.clone();
        // A patch to the worklist or a draft, a move onto one, a delete of one.
        for body in [
            patch(".bram/worklist.json"),
            patch(".bram/worklist-drafts/a.md"),
            "*** Begin Patch\n*** Update File: a.txt\n*** Move to: .bram/worklist-drafts/b.md\n@@\n-a\n+b\n*** End Patch".to_string(),
            "*** Begin Patch\n*** Delete File: .bram/worklist-drafts/a.md\n*** End Patch".to_string(),
        ] {
            let (child, _) = child_cases(
                "codex-rs",
                &root,
                "apply_patch",
                serde_json::json!({ "command": body }),
            );
            assert_eq!(child.reason, "subagent-worklist-write", "{body}");
            assert_eq!(child.message, SUBAGENT_WORKLIST_WRITE_BODY);
        }
        // A child's ordinary edit is still the branch's call; the main session's
        // worklist edit is unchanged by the new rule.
        let (child, _) = child_cases(
            "codex-rs",
            &root,
            "apply_patch",
            serde_json::json!({ "command": patch("child.txt") }),
        );
        assert_ne!(child.reason, "subagent-worklist-write");
        assert_ne!(child.reason, "subagent-lifecycle-call");
        let (_, main) = child_cases(
            "codex-rs",
            &root,
            "apply_patch",
            serde_json::json!({ "command": patch(".bram/worklist-drafts/a.md") }),
        );
        assert_ne!(main.reason, "subagent-worklist-write");

        // OpenCode `patch` is judged by the same branch, with `input` for the text.
        let (child, main) = child_cases(
            "codex-rs",
            &root,
            "apply_patch",
            serde_json::json!({ "input": patch(".bram/worklist-drafts/a.md") }),
        );
        assert_eq!(child.reason, "subagent-worklist-write");
        assert_ne!(main.reason, "subagent-worklist-write");

        // Bash: an inline lifecycle route, and a redirect into a draft.
        let (child, main) = child_cases(
            "codex-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": "curl -4 http://127.0.0.1:1/__worklist/mutate" }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        assert_eq!(lifecycle_body(&child), SUBAGENT_LIFECYCLE_BODY);
        assert_ne!(main.reason, "subagent-lifecycle-call");
        let (child, main) = child_cases(
            "codex-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": "echo x > .bram/worklist-drafts/a.md" }),
        );
        assert_eq!(child.reason, "subagent-worklist-write");
        assert_ne!(main.reason, "subagent-worklist-write");

        // MCP: a write onto the worklist.
        let (child, main) = child_cases(
            "codex-rs",
            &root,
            "mcp__fs__write_file",
            serde_json::json!({ "path": root.join(WORKLIST_REL).to_string_lossy() }),
        );
        assert_eq!(child.reason, "subagent-worklist-write");
        assert_ne!(main.reason, "subagent-worklist-write");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn subagent_write_to_the_intent_file_is_a_lifecycle_call_unless_read_only() {
        let root = managed_claude("subagent-intent-file");
        let intent = root.join(WORKLIST_INTENT_REL).to_string_lossy().to_string();
        let commit = r#"{"nonce":"n","route":"worklist-commit","body":{"ids":["a"]}}"#;
        let search = r#"{"nonce":"n","route":"search","body":{"q":"x"}}"#;
        let patch = |text: &str| {
            format!(
                "*** Begin Patch\n*** Add File: .bram/.worklist-intent.json\n+{}\n*** End Patch",
                text
            )
        };
        // Codex apply_patch and OpenCode patch (the same branch).
        for key in ["command", "input"] {
            let (child, main) = child_cases(
                "codex-rs",
                &root,
                "apply_patch",
                serde_json::json!({ key: patch(commit) }),
            );
            assert_eq!(child.reason, "subagent-lifecycle-call");
            assert_ne!(main.reason, "subagent-lifecycle-call");
            let (child, _) = child_cases(
                "codex-rs",
                &root,
                "apply_patch",
                serde_json::json!({ key: patch(search) }),
            );
            assert_ne!(child.reason, "subagent-lifecycle-call");
        }
        // Codex Bash, JSON quoted the way a shell command carries it.
        let (child, main) = child_cases(
            "codex-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": format!("echo '{commit}' > .bram/.worklist-intent.json") }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        assert_ne!(main.reason, "subagent-lifecycle-call");
        let (child, _) = child_cases(
            "codex-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": format!("echo '{search}' > .bram/.worklist-intent.json") }),
        );
        assert_ne!(child.reason, "subagent-lifecycle-call");
        // A read of the file is not a write.
        let (child, _) = child_cases(
            "codex-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": "cat .bram/.worklist-intent.json" }),
        );
        assert_ne!(child.reason, "subagent-lifecycle-call");
        // Claude-side branches (Claude, OpenCode, Antigravity map onto them).
        let (child, main) = child_cases(
            "claude-rs",
            &root,
            "Write",
            serde_json::json!({ "file_path": intent, "content": commit }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        assert_eq!(
            child.message.split_once('\n').unwrap().1,
            SUBAGENT_LIFECYCLE_BODY
        );
        assert_ne!(main.reason, "subagent-lifecycle-call");
        let (child, _) = child_cases(
            "claude-rs",
            &root,
            "Write",
            serde_json::json!({ "file_path": intent, "content": search }),
        );
        assert_ne!(child.reason, "subagent-lifecycle-call");
        // An Edit fragment can't show the route: refused.
        let (child, _) = child_cases(
            "claude-rs",
            &root,
            "Edit",
            serde_json::json!({ "file_path": intent, "old_string": "a", "new_string": "b" }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        let (child, main) = child_cases(
            "claude-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": format!("echo '{commit}' > .bram/.worklist-intent.json") }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        assert_ne!(main.reason, "subagent-lifecycle-call");
        let (child, _) = child_cases(
            "claude-rs",
            &root,
            "Bash",
            serde_json::json!({ "command": format!("echo '{search}' > .bram/.worklist-intent.json") }),
        );
        assert_ne!(child.reason, "subagent-lifecycle-call");
        let (child, main) = child_cases(
            "claude-rs",
            &root,
            "mcp__fs__write_file",
            serde_json::json!({ "path": intent, "content": commit }),
        );
        assert_eq!(child.reason, "subagent-lifecycle-call");
        assert_ne!(main.reason, "subagent-lifecycle-call");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn intent_route_reading_is_all_or_nothing() {
        assert!(intent_text_is_read_only(r#"{"route": "search-doc"}"#));
        assert!(intent_text_is_read_only(
            r#"{\"route\":\"worklist-will-commit\"}"#
        ));
        assert!(!intent_text_is_read_only(
            r#"{"route":"search"} {"route":"worklist-end"}"#
        ));
        assert!(!intent_text_is_read_only("no route here"));
        assert!(!intent_text_is_read_only(r#"{"route":"#));
    }

    #[test]
    fn message_parity_subagent_lifecycle_call() {
        let root = managed_claude("msg-lifecycle");
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "agent_id": "agent-7",
            "tool_input": {"command": "curl -sS http://127.0.0.1:1/__worklist/mutate"},
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, "subagent-lifecycle-call");
        assert_eq!(
            body_of(&v),
            "Worklist lifecycle calls (/__worklist/resolve, /__worklist/mutate, worklist-commit, and every other route that changes the Worklist or posts to the user) stay in the orchestrator's own turn, after delegated subagents return. A subagent transcript cannot make them directly. See 'Delegating worklist items to subagents' in conventions.md."
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn message_parity_forge_sha_unresolved() {
        // cwd is a non-repo scratch dir, so `git cat-file`
        // exits nonzero and the verdict is `bad` with the SHA as its detail.
        let root = managed_claude("msg-forge-sha");
        let sha = "0123456789abcdef0123456789abcdef01234567";
        let v = claude_decide(serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {
                "command": format!(
                    "gh issue comment 5 --body \"Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\\n\\nSee {sha}\""
                ),
            },
            "cwd": root.to_string_lossy(),
        }));
        assert_eq!(v.reason, format!("forge-sha-unresolved:{sha}"));
        assert_eq!(
            body_of(&v),
            format!("The body contains a full commit SHA that does not resolve in this repository:\n    {sha}\nA fabricated or rebase-orphaned SHA renders as an ordinary link and 404s silently. Resolve the real hash with `git rev-parse <short-sha>` (or `git log --oneline`) and retry. See judell/bram#277.")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    fn forge_sha_test_git(root: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("git")
            .args([
                "-c",
                "user.name=Guard test",
                "-c",
                "user.email=guard@example.test",
            ])
            .args(args)
            .current_dir(root)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_string()
    }

    #[test]
    fn forge_sha_remote_tracking_refs_and_provider_denials() {
        let root = managed_claude("forge-sha-remote");
        forge_sha_test_git(&root, &["init", "--initial-branch=main"]);
        let tree = forge_sha_test_git(&root, &["hash-object", "-w", "-t", "tree", "--stdin"]);
        let pushed = forge_sha_test_git(&root, &["commit-tree", &tree, "-m", "base"]);
        forge_sha_test_git(&root, &["update-ref", "refs/heads/main", &pushed]);
        let command = "gh issue comment 5 --body-file comment.md";
        let write_body = |text: &str| {
            std::fs::write(
                root.join("comment.md"),
                format!("Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):\n\n{text}\n"),
            ).unwrap();
        };
        let payload = serde_json::json!({
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "cwd": root.to_string_lossy(),
        });
        let assert_allowed = || {
            assert_eq!(forge_sha_verdict(command, &root).0, "ok");
            for provider in ["claude-rs", "codex-rs"] {
                let v = shadow_worklist_decision(provider, &payload).unwrap();
                assert_eq!(v.decision, "allow", "{provider}: {}", v.message);
            }
        };

        // A local commit in a repo with no tracking refs is still allowed,
        // including a configured remote that has never been pushed/fetched.
        write_body(&format!(
            "See https://github.com/judell/bram/commit/{pushed}"
        ));
        assert_allowed();
        forge_sha_test_git(&root, &["init", "--bare", "remote.git"]);
        forge_sha_test_git(&root, &["remote", "add", "origin", "./remote.git"]);
        assert_allowed();
        forge_sha_test_git(
            &root,
            &["push", "origin", "refs/heads/main:refs/heads/main"],
        );
        assert_allowed();

        // A descendant exists locally (including a local tag), but no remote
        // contains it. Check a body with both SHAs, not only a lone citation.
        let local =
            forge_sha_test_git(&root, &["commit-tree", &tree, "-p", &pushed, "-m", "local"]);
        forge_sha_test_git(&root, &["update-ref", "refs/heads/main", &local]);
        forge_sha_test_git(&root, &["update-ref", "refs/tags/local-only", &local]);
        write_body(&format!(
            "Base {pushed}; see https://github.com/judell/bram/commit/{local}"
        ));
        assert_eq!(
            forge_sha_verdict(command, &root),
            ("unpushed", local.clone())
        );
        let claude = claude_decide(payload.clone());
        assert_eq!(claude.decision, "deny");
        assert_eq!(claude.reason, format!("forge-sha-unpushed:{local}"));
        assert_eq!(body_of(&claude), forge_sha_unpushed_message(&local));
        let codex = shadow_worklist_decision("codex-rs", &payload).unwrap();
        assert_eq!(codex.decision, "deny");
        assert!(codex.message.contains(&forge_sha_unpushed_message(&local)));
        assert!(codex.message.contains("Push the commit first"));
        assert!(codex.message.contains("short SHA in backticks"));

        // The suggested non-link citation works without pushing.
        write_body(&format!("Local commit `{}`", &local[..8]));
        assert_allowed();

        // Any remote counts (URL matching is deliberately outside #391).
        forge_sha_test_git(&root, &["remote", "rename", "origin", "fork"]);
        forge_sha_test_git(&root, &["push", "fork", "refs/heads/main:refs/heads/main"]);
        write_body(&format!("Base {pushed}; now pushed {local}"));
        assert_allowed();
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn expander_optional_fields_parse_and_commit_is_checked() {
        let with = "<details>\n<summary>Jon's Claude speaking from github.com/judell/bram</summary>\n\n- Bram: v0.8.6\n- Model: Opus 5.5\n- Subagent: none\n- OS: macOS\n- Machine: Tuck\n- Commit: COMMIT+dirty\n- Item: forge-signature-as-expander\n- Agent CLI: Claude Code 2.1.322\n</details>\n";
        let first = with.replace("COMMIT", "0b2ce8f3");
        let (sig, _) = parse_body_signature(&first).unwrap();
        assert_eq!(sig.commit, Some("0b2ce8f3"));
        assert_eq!(sig.item, Some("forge-signature-as-expander"));
        assert_eq!(sig.agent_cli, Some("Claude Code 2.1.322"));
        let (plain, _) = parse_body_signature(EXPANDER).unwrap();
        assert_eq!(
            (plain.commit, plain.item, plain.agent_cli),
            (None, None, None)
        );
        let (one, _) = parse_body_signature(
            "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/judell/bram):",
        )
        .unwrap();
        assert_eq!((one.commit, one.item, one.agent_cli), (None, None, None));

        let root = scratch("expander-commit");
        forge_sha_test_git(&root, &["init", "--initial-branch=main"]);
        let tree = forge_sha_test_git(&root, &["hash-object", "-w", "-t", "tree", "--stdin"]);
        let head = forge_sha_test_git(&root, &["commit-tree", &tree, "-m", "base"]);
        forge_sha_test_git(&root, &["update-ref", "refs/heads/main", &head]);
        let command = "gh issue comment 5 --body-file comment.md";
        let verdict = |body: &str| {
            std::fs::write(root.join("comment.md"), body).unwrap();
            forge_sha_verdict(command, &root)
        };
        // Resolvable (short, with +dirty) is allowed; none is allowed.
        let good = with.replace("COMMIT", &head[..8]);
        assert_eq!(verdict(&good).0, "ok");
        assert_eq!(verdict(EXPANDER).0, "ok");
        // Unresolvable is denied with the unresolved-sha reason.
        let bad = with.replace("COMMIT", "deadbeef");
        assert_eq!(verdict(&bad), ("bad", "deadbeef".to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn forge_sha_missing_git_fails_open() {
        let root = scratch("forge-sha-missing-git");
        let command = "gh issue comment 5 --body '0123456789abcdef0123456789abcdef01234567'";
        assert_eq!(
            forge_sha_verdict_with_git(command, &root, &root.join("missing-git")),
            ("unparsed", "git-unavailable".into())
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn forge_sha_failed_remote_probes_fail_open() {
        use std::os::unix::fs::PermissionsExt;
        let root = scratch("forge-sha-failed-probes");
        let git = root.join("fake-git");
        let command = "gh issue comment 5 --body '0123456789abcdef0123456789abcdef01234567'";
        for (script, detail) in [
            (
                "#!/bin/sh\nif [ \"$1\" = cat-file ]; then exit 0; fi\nexit 2\n",
                "git-remote-refs-error",
            ),
            (
                "#!/bin/sh\nif [ \"$1\" = cat-file ]; then exit 0; fi\ncase \"$*\" in *--contains*) exit 2;; esac\nprintf 'refs/remotes/origin/main\\n'\n",
                "git-remote-contains-error",
            ),
        ] {
            std::fs::write(&git, script).unwrap();
            std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(
                forge_sha_verdict_with_git(command, &root, &git),
                ("unparsed", detail.into())
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}

// --- Codex policy tests -------------------------------------------------------

#[cfg(test)]
mod codex_guard_policy_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bram-codex-policy-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// A patch replacing the whole worklist file.
    fn replacement_patch(old_content: &str, new_content: &str) -> String {
        let mut out = format!("*** Begin Patch\n*** Update File: {}\n@@\n", WORKLIST_REL);
        for line in old_content.split_inclusive('\n') {
            out.push('-');
            out.push_str(line);
        }
        for line in new_content.split_inclusive('\n') {
            out.push('+');
            out.push_str(line);
        }
        out.push_str("*** End Patch\n");
        out
    }

    fn pretty(v: &Value) -> String {
        serde_json::to_string_pretty(v).unwrap() + "\n"
    }

    // --- bash write / read corpus --------------------------------------------

    #[test]
    fn codex_bash_write_commands_are_writes() {
        for c in [
            "echo x > out.txt",
            "printf x >> out.txt",
            "git commit -m test",
            "rm stale.txt",
            "echo hi > /dev/stdout",
            "cat > src-tauri/src/lib.rs",
            "cat > /tmp/b.md && git commit -m x",
        ] {
            assert!(bash_writes(c), "{c}");
        }
    }

    #[test]
    fn codex_bash_read_commands_are_reads() {
        for c in [
            "ls -la",
            "git status --short",
            "curl -I https://example.com",
            "git ls-files x >/dev/null 2>&1",
            "echo hi > /dev/null",
            "echo hi >> /dev/zero",
            "cat > /tmp/body.md",
            "cat > /private/tmp/x/body.md",
        ] {
            assert!(!bash_writes(c), "{c}");
        }
    }

    // --- apply_patch reconstruction + validators -----------------------------

    #[test]
    fn apply_patch_worklist_reconstruction_and_validators() {
        let root = scratch("patch");
        crate::guard_policy::test_make_state_dir(&root).unwrap();

        let old_doc = serde_json::json!({
            "description": "",
            "items": [{"id": "existing", "status": "proposed", "file": "a.txt"}]
        });
        let old_content = pretty(&old_doc);
        std::fs::write(root.join(WORKLIST_REL), &old_content).unwrap();

        let new_item_doc = serde_json::json!({
            "description": "",
            "items": [
                {"id": "existing", "status": "proposed", "file": "a.txt"},
                {"id": "new-item", "status": "proposed", "file": "b.txt"}
            ]
        });
        let new_item_content = pretty(&new_item_doc);
        let applied = worklist_content_after_apply_patch(
            &root,
            &root,
            &replacement_patch(&old_content, &new_item_content),
        );
        assert_eq!(applied.as_deref(), Some(new_item_content.as_str()));
        let applied = applied.unwrap();
        assert_eq!(
            worklist_items_violating_draft_only(&applied),
            Some(Vec::new())
        );
        assert_eq!(
            worklist_state_changes(
                &codex_items_by_id(&old_content),
                &codex_items_by_id(&applied)
            ),
            (Vec::new(), Vec::new())
        );

        // Inline prose on a new proposed item is rejected.
        let inline_doc = serde_json::json!({
            "description": "",
            "items": [
                {"id": "existing", "status": "proposed", "file": "a.txt"},
                {"id": "inline-item", "status": "proposed", "file": "b.txt",
                 "before": "old", "after": "new"}
            ]
        });
        let inline_content = pretty(&inline_doc);
        let inline_bad = worklist_items_violating_draft_only(&inline_content).unwrap();
        assert!(!inline_bad.is_empty());
        assert_eq!(inline_bad[0].0, "inline-item");
        // The patch-text validator also flags an apply_patch adding inline prose.
        let inline_patch_bad =
            patch_adds_violating_draft_only(&replacement_patch(&old_content, &inline_content));
        assert!(!inline_patch_bad.is_empty());
        assert!(inline_patch_bad[0].1.join(" ").contains("inline"));

        // A status transition is a mechanical change.
        let transitioned =
            old_content.replace("\"status\": \"proposed\"", "\"status\": \"applied\"");
        assert_eq!(
            worklist_state_changes(
                &codex_items_by_id(&old_content),
                &codex_items_by_id(&transitioned)
            ),
            (
                Vec::new(),
                vec![(
                    "existing".to_string(),
                    "proposed".to_string(),
                    "applied".to_string()
                )]
            )
        );

        let removed = pretty(&serde_json::json!({"description": "", "items": []}));
        assert_eq!(
            worklist_state_changes(
                &codex_items_by_id(&old_content),
                &codex_items_by_id(&removed)
            ),
            (
                vec![("existing".to_string(), "proposed".to_string())],
                Vec::new()
            )
        );

        // `_patch_removes_worklist_items` is the fallback when the post-patch
        // file cannot be rebuilt.
        let prune_patch = format!(
            "*** Begin Patch\n*** Update File: {}\n@@\n-    \"id\": \"existing\",\n*** End Patch\n",
            WORKLIST_REL
        );
        assert_eq!(
            patch_removes_worklist_items(&root, &prune_patch),
            vec![("existing".to_string(), "proposed".to_string())]
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn patch_targets_reads_both_patch_dialects() {
        let ti = serde_json::json!({
            "input": "*** Begin Patch\n*** Update File: app/a.txt\n*** Add File: app/b.txt\n\
        *** Delete File: app/c.txt   \n*** End Patch\n"
        });
        assert_eq!(
            patch_targets(&ti),
            vec!["app/a.txt", "app/b.txt", "app/c.txt"]
        );
        assert_eq!(
            patch_targets(&serde_json::json!({"patch": "--- a/x\n+++ b/app/d.txt\n"})),
            vec!["app/d.txt"]
        );
        assert!(patch_targets(&serde_json::json!({"content": "no patch here"})).is_empty());
        assert!(patch_targets(&serde_json::json!({})).is_empty());
    }

    // --- opt-out parity ------------------------------------------------------

    #[test]
    fn codex_opt_out_phrase_parity() {
        assert!(has_opt_out("just do it"));
        assert!(!has_opt_out("Skip the worklist"));
        assert!(!has_opt_out("commit this directly"));
        assert!(!has_opt_out("looks good"));
        assert!(!has_opt_out("go ahead and merge"));
        assert!(!has_opt_out(""));
    }

    // forge-body-fold-enforced: the Codex deny site traces the stable reason
    // code, not the message's first line, and shares the Claude message.
    #[test]
    fn codex_long_forge_body_unfolded_is_denied() {
        let td = scratch("codex-forge-body-fold");
        let sig = "Jon's Codex (main thread, GPT-5.6-sol) speaking from the Bram project (github.com/judell/bram):";
        let lines: String = (1..=40).map(|n| format!("- finding {n}\n")).collect();
        let body = format!("{sig}\n\n{lines}");
        let p = td.join("long.md");
        std::fs::write(&p, &body).unwrap();
        let cmd = format!("gh issue comment 5 --body-file {}", p.display());
        let v = decide(&td, "Bash", serde_json::json!({ "command": cmd }));
        assert_eq!(v.decision, "deny");
        assert_eq!(v.reason, "long-forge-body-unfolded");
        let chars = body[sig.len()..].trim().chars().count();
        assert_eq!(v.message, long_forge_body_unfolded_message(40, chars));
        let _ = std::fs::remove_dir_all(&td);
    }

    // --- pending-intent gate -------------------------------------------------

    #[test]
    fn intent_write_verdict_gate() {
        let root = scratch("intent");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        let intent_path = root.join(WORKLIST_INTENT_REL);

        assert_eq!(
            intent_write_verdict(&root),
            ("allow", IntentDetail::NoPending)
        );

        std::fs::write(
            &intent_path,
            serde_json::json!({"nonce": "n1", "route": "worklist-mutate", "body": {}}).to_string(),
        )
        .unwrap();
        let (verdict, detail) = intent_write_verdict(&root);
        assert_eq!(verdict, "deny");
        match &detail {
            IntentDetail::Pending {
                nonce,
                route,
                age_seconds,
            } => {
                assert_eq!(nonce.as_deref(), Some("n1"));
                assert_eq!(route.as_deref(), Some("worklist-mutate"));
                assert!((*age_seconds as f64) < INTENT_STALE_SECONDS);
            }
            other => panic!("expected Pending, got {:?}", other),
        }

        // Backdated mtime -> allow, traced as an overwrite rather than a
        // collision.
        std::fs::File::options()
            .write(true)
            .open(&intent_path)
            .and_then(|f| f.set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        assert_eq!(
            intent_write_verdict(&root),
            ("allow", IntentDetail::StaleOverwrite)
        );

        // Unparsable but FRESH -> deny, with nonce/route reported as None.
        std::fs::write(&intent_path, "not json").unwrap();
        let (verdict, detail) = intent_write_verdict(&root);
        assert_eq!(verdict, "deny");
        match &detail {
            IntentDetail::Pending { nonce, route, .. } => {
                assert!(nonce.is_none() && route.is_none());
            }
            other => panic!("expected Pending, got {:?}", other),
        }
        assert!(intent_pending_message("Bash", &detail).starts_with(
            "Bash blocked: .bram/.worklist-intent.json already holds a pending \
request (route=None, nonce=None, age=0s)"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    // --- codex-specific helpers ------------------------------------------------

    #[test]
    fn codex_helpers_match_the_python_predicates() {
        assert!(is_worklist_citation(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-citations/x.json"
        ));
        assert!(!is_worklist_citation(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-citations/sub/x.json"
        ));
        assert!(!is_worklist_citation(
            Path::new("/nonexistent-issue-469"),
            ".bram/worklist-citations/x.md"
        ));
        assert!(is_coordination_file(
            Path::new("/nonexistent-issue-469"),
            WORKLIST_INTENT_REL
        ));
        assert!(is_coordination_file(
            Path::new("/nonexistent-issue-469"),
            WORKLIST_RESULT_REL
        ));
        assert!(!is_coordination_file(
            Path::new("/nonexistent-issue-469"),
            WORKLIST_REL
        ));
        // Codex normalize_target joins against the payload cwd, not the process cwd.
        let root = Path::new("/tmp/proj");
        assert_eq!(
            codex_normalize_target(root, root, "app/x.txt").as_deref(),
            Some("app/x.txt")
        );
        assert_eq!(
            codex_normalize_target(root, root, "/tmp/proj/app/x.txt").as_deref(),
            Some("app/x.txt")
        );
        assert_eq!(codex_normalize_target(root, root, "/etc/hosts"), None);
        assert_eq!(
            codex_normalize_target(root, root, "/tmp/proj").as_deref(),
            Some("")
        );
        assert_eq!(codex_normalize_target(root, root, ""), None);
        assert_eq!(py_splitlines("a\nb\r\nc\rd"), vec!["a", "b", "c", "d"]);
        assert_eq!(py_splitlines("a\n"), vec!["a"]);
        assert!(py_splitlines("").is_empty());
        // items_by_id skips blank/non-string ids instead of collapsing the map.
        let text = r#"{"items":[{"id":"a"},{"no":"id"},{"id":""},{"id":"b"}]}"#;
        let m = codex_items_by_id(text);
        assert_eq!(
            m.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        let ids: Vec<String> = items_map(text).into_iter().map(|(k, _)| k).collect();
        assert_eq!(ids, vec!["a", "", "b"], "the Claude policy keeps the rest");
        assert_eq!(worklist_items_without_id(text), 1);
    }

    // --- pipeline-level checks -------------------------------------------------

    fn managed(name: &str) -> PathBuf {
        let root = scratch(name);
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        root
    }

    fn decide(root: &Path, tool: &str, ti: Value) -> ShadowVerdict {
        shadow_worklist_decision(
            "codex-rs",
            &serde_json::json!({
                "hook_event_name": "PreToolUse",
                "tool_name": tool,
                "tool_input": ti,
                "cwd": root.to_string_lossy(),
            }),
        )
        .unwrap()
    }

    #[test]
    fn unmanaged_cwd_allows_everything() {
        let root = scratch("unmanaged");
        let v = decide(&root, "Bash", serde_json::json!({"command": "rm -rf x"}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_bash_pipeline_branches() {
        let root = managed("codex-bash");

        let v = decide(&root, "Bash", serde_json::json!({"command": "ls -la"}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "git ls-files x >/dev/null 2>&1"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "bash-write-nonrepo-target")
        );

        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "rm stale.txt"}),
        );
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason
                .starts_with("bash-write-no-coverage:token=rm:root="),
            "{}",
            v.reason
        );

        // Any coverage at all opens the Bash gate.
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({
                "version": 1,
                "items": [{"id": "i1", "status": "proposed", "files": ["app/x.txt"]}]
            })
            .to_string(),
        )
        .unwrap();
        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "rm stale.txt"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );
        std::fs::remove_file(root.join(WORKLIST_REL)).unwrap();

        // The drafts substring and the intent channel are lifecycle writes.
        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "echo x > .bram/worklist-drafts/a.md"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "echo '{}' > .bram/.worklist-intent.json"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        std::fs::write(root.join(WORKLIST_INTENT_REL), "{\"nonce\":\"n9\"}").unwrap();
        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "echo '{}' > .bram/.worklist-intent.json"}),
        );
        assert_eq!(v.decision, "deny");
        assert!(v.reason.starts_with("intent-pending"), "{}", v.reason);
        std::fs::remove_file(root.join(WORKLIST_INTENT_REL)).unwrap();

        // gh --body @ still denies, ahead of everything else.
        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "gh issue comment 5 --body @body.md"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "gh-body-at-antipattern")
        );

        assert!(v.message.contains("\nDetected: gh issue comment"));

        // Unsigned forge write.
        let v = decide(
            &root,
            "Bash",
            serde_json::json!({"command": "gh issue comment 5 --body \"no signature here\""}),
        );
        assert_eq!(v.reason, "crossboundary-unsigned");

        // A push with a fresh consumed approval rides the grace.
        std::fs::write(
            root.join(AUTH_REL),
            serde_json::json!({"kind": "approved", "consumedAtMs": now_ms()}).to_string(),
        )
        .unwrap();
        let v = decide(&root, "Bash", serde_json::json!({"command": "git push"}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "post-commit-push-grace")
        );
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_apply_patch_pipeline_branches() {
        let root = managed("codex-patch-pipe");

        // Unparseable patch payload.
        let v = decide(
            &root,
            "apply_patch",
            serde_json::json!({"input": "nothing"}),
        );
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason.starts_with("patch-targets-unparsed"),
            "{}",
            v.reason
        );

        // Uncovered project file.
        let patch = "*** Begin Patch\n*** Update File: app/x.txt\n@@\n-a\n+b\n*** End Patch\n";
        let v = decide(&root, "apply_patch", serde_json::json!({"input": patch}));
        assert_eq!(v.decision, "deny");
        assert_eq!(v.target, "app/x.txt");
        assert!(
            v.reason.starts_with("no-coverage-no-opt-out:root="),
            "{}",
            v.reason
        );

        // Covered by a proposed item. The worklist file is newline-terminated
        // because `replacement_patch` builds one patch line per line with its
        // terminator.
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({
                "version": 1,
                "items": [{"id": "i1", "status": "proposed", "files": ["app/x.txt"]}]
            })
            .to_string()
                + "\n",
        )
        .unwrap();
        let v = decide(&root, "apply_patch", serde_json::json!({"input": patch}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        // Drafts, citations, and the result file are exempt without coverage.
        for (rel, label) in [
            (".bram/worklist-drafts/i1.md", "draft"),
            (".bram/worklist-citations/i1.json", "citation"),
            (WORKLIST_RESULT_REL, "result"),
        ] {
            let p = format!(
                "*** Begin Patch\n*** Update File: {}\n@@\n-a\n+b\n*** End Patch\n",
                rel
            );
            let v = decide(&root, "apply_patch", serde_json::json!({"input": p}));
            assert_eq!(
                (v.decision.as_str(), v.reason.as_str()),
                ("allow", "passed-checks"),
                "{label}"
            );
        }

        // A patch that prunes an item is a mechanical change.
        let old = std::fs::read_to_string(root.join(WORKLIST_REL)).unwrap();
        let prune = replacement_patch(
            &old,
            &(serde_json::json!({"version": 2, "items": []}).to_string() + "\n"),
        );
        let v = decide(&root, "apply_patch", serde_json::json!({"input": prune}));
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason.starts_with("mechanical-worklist-change"),
            "{}",
            v.reason
        );

        // A stale version bump.
        let stale = replacement_patch(
            &old,
            &(serde_json::json!({
                "version": 1,
                "items": [
                    {"id": "i1", "status": "proposed", "files": ["app/x.txt"]},
                    {"id": "i2", "status": "proposed", "files": ["app/y.txt"]}
                ]
            })
            .to_string()
                + "\n"),
        );
        let v = decide(&root, "apply_patch", serde_json::json!({"input": stale}));
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason.starts_with("stale-worklist-version"),
            "{}",
            v.reason
        );

        // A correct bump authors cleanly.
        let good = replacement_patch(
            &old,
            &(serde_json::json!({
                "version": 2,
                "items": [
                    {"id": "i1", "status": "proposed", "files": ["app/x.txt"]},
                    {"id": "i2", "status": "proposed", "files": ["app/y.txt"]}
                ]
            })
            .to_string()
                + "\n"),
        );
        let v = decide(&root, "apply_patch", serde_json::json!({"input": good}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        // Inline prose on a proposed item.
        let prose = replacement_patch(
            &old,
            &(serde_json::json!({
                "version": 2,
                "items": [{"id": "i1", "status": "proposed", "files": ["app/x.txt"], "before": "x"}]
            })
            .to_string()
                + "\n"),
        );
        let v = decide(&root, "apply_patch", serde_json::json!({"input": prose}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("deny", "worklist-inline-prose")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn issue_309_codex_worktree_pipeline_maps_only_coverage() {
        let root = managed("codex-worktree");
        std::fs::write(
            root.join(WORKLIST_REL),
            serde_json::json!({
                "version": 1,
                "items": [{
                    "id": "i1",
                    "status": "proposed",
                    "files": ["app/x.txt", "components"]
                }]
            })
            .to_string()
                + "\n",
        )
        .unwrap();

        let patch = |rel: &str| {
            format!(
                "*** Begin Patch\n*** Update File: {}\n@@\n-a\n+b\n*** End Patch\n",
                rel
            )
        };

        let v = decide(
            &root,
            "apply_patch",
            serde_json::json!({
                "input": patch(".claude/worktrees/agent-a/app/x.txt")
            }),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );
        assert_eq!(v.target, ".claude/worktrees/agent-a/app/x.txt");

        let v = decide(
            &root,
            "apply_patch",
            serde_json::json!({
                "input": patch(
                    ".claude/worktrees/agent-a/components/nested/y.xmlui"
                )
            }),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        let v = decide(
            &root,
            "apply_patch",
            serde_json::json!({
                "input": patch(".claude/worktrees/agent-a/app/y.txt")
            }),
        );
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason.contains(":worktree=agent-a"),
            "reason: {}",
            v.reason
        );
        assert_eq!(v.target, ".claude/worktrees/agent-a/app/y.txt");

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_mcp_pipeline_branches() {
        let root = managed("codex-mcp");

        let v = decide(
            &root,
            "mcp__filesystem__read_text_file",
            serde_json::json!({"path": "app/x.txt"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );

        // judell/bram#384 retires #360's fail-closed-then-bypass design for
        // this exact shape: "contents" was never a recognized key, and its
        // value "x" is a bare, slash-free token resolving to zero structural
        // candidates, so this call cannot name a repo file at all. It is now
        // allowed outright -- no direct-edit grant required -- with the
        // observe-only residue traced.
        let v = decide(
            &root,
            "mcp__filesystem__write_file",
            serde_json::json!({"contents": "x"}),
        );
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "mcp-no-candidate-paths")
        );
        let events = std::fs::read_to_string(root.join(".bram/bram-traces/hook-events.log"))
            .unwrap_or_default();
        assert!(
            events.contains("mcp-write-verb-no-candidate-paths")
                && events.contains("mcp__filesystem__write_file"),
            "events: {events}"
        );

        let v = decide(
            &root,
            "mcp__filesystem__write_file",
            serde_json::json!({"path": root.join("app/y.txt").to_string_lossy()}),
        );
        assert_eq!(v.decision, "deny");
        assert!(
            v.reason.starts_with("no-coverage-no-opt-out:root="),
            "{}",
            v.reason
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unknown_tool_names_pass_through() {
        let root = managed("codex-other");
        let v = decide(&root, "Read", serde_json::json!({"file_path": "x"}));
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

// issue-469: the state folder's own cases. Since issue-469-retire-resources
// the coverage above builds its fixtures under `.bram/` too; these check what
// counts as a state folder, and that the pre-0.8.4 `resources/` is an
// ordinary project folder to the guard.
#[cfg(test)]
mod state_dir_tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("bram-state-dir-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// A `.bram/` as Bram makes it: `.gitignore` of `*` (judell/bram#469).
    fn mark_dot_bram(dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(".gitignore"), "*\n").unwrap();
    }

    #[test]
    fn foreign_dot_bram_is_not_adopted() {
        let root = scratch("foreign");
        // Index-style files, no marker: not Bram's, so not a state folder.
        std::fs::create_dir_all(root.join(".bram")).unwrap();
        std::fs::write(root.join(".bram/index.json"), "{}").unwrap();
        assert!(!is_bram_state_dir(&root));
        assert!(!has_state_dir(&root));
        assert!(state_dir_candidates(&root).is_empty());
        // A `.gitignore` that is not exactly `*` is not the marker.
        std::fs::write(root.join(".bram/.gitignore"), "node_modules\n").unwrap();
        assert!(!has_state_dir(&root));
        std::fs::write(root.join(".bram/.gitignore"), "*\n").unwrap();
        assert!(has_state_dir(&root));
        assert_eq!(state_dir_candidates(&root), vec![root.join(".bram")]);
        std::fs::remove_file(root.join(".bram/.gitignore")).unwrap();
        std::fs::write(root.join(".bram/.migrated-from"), "x 2026-11-11T00:00:00Z").unwrap();
        assert!(has_state_dir(&root));
    }

    fn unmarked_fixture(name: &str, files: &[&str], dirs: &[&str]) -> PathBuf {
        let root = scratch(name);
        let dot = root.join(".bram");
        std::fs::create_dir_all(&dot).unwrap();
        for f in files {
            std::fs::write(dot.join(f), "{}").unwrap();
        }
        for d in dirs {
            std::fs::create_dir_all(dot.join(d)).unwrap();
        }
        root
    }

    #[test]
    fn unmarked_bram_dir_is_told_from_a_foreign_one() {
        // judell/bram#522: Bram's own entries with real state, no marker.
        let root = unmarked_fixture(
            "unmarked-bram",
            &[
                "worklist.json",
                ".worklist-authorization.json",
                ".bram-port",
            ],
            &["worklist-drafts", "bram-traces"],
        );
        assert!(is_unmarked_bram_dir(&root));
        // Still not adopted.
        assert!(!is_bram_state_dir(&root));
        assert!(!has_state_dir(&root));
        // A foreign entry (the CodeExam case) keeps it foreign.
        std::fs::write(root.join(".bram/index-1.json"), "{}").unwrap();
        assert!(!is_unmarked_bram_dir(&root));
        // Marking refuses a foreign folder and writes nothing.
        assert!(mark_unmarked_bram_dir(&root).is_err());
        assert!(!root.join(".bram/.gitignore").exists());
    }

    #[test]
    fn uninstall_leftover_is_told_from_unmarked_and_foreign() {
        // uninstall-quit-and-hold-fixes: the note makes the folder a leftover,
        // not an older Bram's folder, whatever else is in it.
        let root = unmarked_fixture("leftover", &["worklist.json"], &["worklist-drafts"]);
        assert!(is_unmarked_bram_dir(&root));
        assert!(!is_uninstall_leftover(&root));
        std::fs::write(root.join(".bram").join(UNINSTALL_INCOMPLETE), "{}").unwrap();
        assert!(is_uninstall_leftover(&root));
        assert!(!is_unmarked_bram_dir(&root));
        assert!(mark_unmarked_bram_dir(&root).is_err());
        // A marker that survived the aborted walk doesn't make it Bram's
        // again: the note outranks both markers (seen live: `.migrated-from`
        // survived while `.gitignore` went, bram-next-demo 2026-12-09).
        std::fs::write(root.join(".bram/.migrated-from"), "resources\n").unwrap();
        assert!(is_uninstall_leftover(&root));
        assert!(!is_bram_state_dir(&root));
        assert!(!has_state_dir(&root));
        std::fs::write(root.join(".bram/.gitignore"), "*\n").unwrap();
        assert!(is_uninstall_leftover(&root));
        assert!(!is_bram_state_dir(&root));
        // Without the note, the markers rule as before.
        std::fs::remove_file(root.join(".bram").join(UNINSTALL_INCOMPLETE)).unwrap();
        assert!(!is_uninstall_leftover(&root));
        assert!(is_bram_state_dir(&root));
    }

    #[test]
    fn unmarked_bram_dir_needs_real_state_and_no_foreign_gitignore() {
        // Bram-shaped files but no board, drafts or approval record: foreign.
        let root = unmarked_fixture("unmarked-no-state", &[".bram-port"], &["bram-traces"]);
        assert!(!is_unmarked_bram_dir(&root));
        // An empty folder is foreign too.
        let empty = unmarked_fixture("unmarked-empty", &[], &[]);
        assert!(!is_unmarked_bram_dir(&empty));
        // A .gitignore that isn't the marker was not Bram's doing.
        let other = unmarked_fixture("unmarked-gitignore", &["worklist.json"], &[]);
        std::fs::write(other.join(".bram/.gitignore"), "node_modules\n").unwrap();
        assert!(!is_unmarked_bram_dir(&other));
        // The pure rule, with Windows-looking names left out of play: only
        // top-level names are classified.
        let bram = |n: &str| n.starts_with("worklist") || n == ".bram-port";
        let names = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(names_are_unmarked_bram(&names(&["worklist.json"]), &bram));
        assert!(!names_are_unmarked_bram(&names(&[".bram-port"]), &bram));
        assert!(!names_are_unmarked_bram(
            &names(&["worklist.json", "index-1.json"]),
            &bram
        ));
        assert!(!names_are_unmarked_bram(&[], &bram));
    }

    #[test]
    fn another_tools_dotfile_keeps_the_folder_foreign() {
        let root = unmarked_fixture("unmarked-dotfile", &["worklist.json"], &[]);
        assert!(is_unmarked_bram_dir(&root));
        std::fs::write(root.join(".bram/.someothertool"), "x").unwrap();
        assert!(!is_unmarked_bram_dir(&root));
        // Dotfiles Bram writes by name still count.
        let ok = unmarked_fixture(
            "unmarked-bram-dotfiles",
            &[
                "worklist.json",
                ".bram-port",
                ".inflight-claim.json",
                ".worklist-authorization.json",
                ".host-notes.json",
            ],
            &[],
        );
        assert!(is_unmarked_bram_dir(&ok));
    }

    #[test]
    fn os_junk_is_neutral_in_the_unmarked_rule() {
        let root = unmarked_fixture(
            "unmarked-junk",
            &["worklist.json", ".DS_Store", "Thumbs.db", "._worklist.json"],
            &[],
        );
        assert!(is_unmarked_bram_dir(&root));
        let alone = unmarked_fixture("unmarked-junk-alone", &[".DS_Store", "DESKTOP.INI"], &[]);
        assert!(!is_unmarked_bram_dir(&alone));
    }

    #[test]
    fn marking_an_unmarked_bram_dir_writes_the_marker_and_changes_nothing_else() {
        let root = unmarked_fixture("unmarked-mark", &["worklist.json"], &["worklist-drafts"]);
        assert!(mark_unmarked_bram_dir(&root).is_ok());
        assert_eq!(
            std::fs::read_to_string(root.join(".bram/.gitignore")).unwrap(),
            "*\n"
        );
        assert!(is_bram_state_dir(&root));
        assert!(!is_unmarked_bram_dir(&root));
        assert!(root.join(".bram/worklist.json").exists());
        // Already marked: nothing more to mark.
        assert!(mark_unmarked_bram_dir(&root).is_err());
    }

    fn managed(name: &str, folder: &str) -> PathBuf {
        let root = scratch(name);
        std::fs::create_dir_all(root.join(folder)).unwrap();
        if folder == ".bram" {
            mark_dot_bram(&root.join(folder));
        }
        std::fs::create_dir_all(root.join("app")).unwrap();
        std::fs::write(root.join(folder).join(AUTH_LEAF), "{}").unwrap();
        root
    }

    fn write_payload(provider: &str, root: &Path, target: &Path, content: &str) -> ShadowVerdict {
        shadow_worklist_decision(
            provider,
            &serde_json::json!({
                "tool_name": "Write",
                "tool_input": {"file_path": target.to_string_lossy(), "content": content},
                "cwd": root.to_string_lossy(),
            }),
        )
        .unwrap()
    }

    #[test]
    fn resolver_names_dot_bram_and_skips_the_home_folder() {
        let root = scratch("resolver");
        assert_eq!(state_dir_name(&root), ".bram");
        assert_eq!(state_rel(&root, WORKLIST_LEAF), ".bram/worklist.json");
        assert_eq!(
            state_path(&root, AUTH_LEAF),
            root.join(".bram/.worklist-authorization.json")
        );
        // No `.bram/` yet: nothing to walk to, nothing to write into.
        assert!(state_dir_candidates(&root).is_empty());
        assert!(!has_state_dir(&root));
        // The pre-0.8.4 folder is never a candidate.
        std::fs::create_dir_all(root.join("resources")).unwrap(); // state-dir: literal ok (the retired name, under test)
        std::fs::write(root.join("resources").join(AUTH_LEAF), "{}").unwrap(); // state-dir: literal ok (the retired name, under test)
        assert!(state_dir_candidates(&root).is_empty());
        mark_dot_bram(&root.join(".bram"));
        assert_eq!(state_dir(&root), root.join(".bram"));
        assert_eq!(state_dir_candidates(&root), vec![root.join(".bram")]);
        // `~/.bram` holds the guard binary: never a project's state folder.
        assert!(!has_project_bram_dir(&root, Some(&root)));
        assert!(state_dir_candidates_with_home(&root, Some(&root)).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn predicates_follow_the_resolved_folder() {
        let root = scratch("predicates");
        mark_dot_bram(&root.join(".bram"));
        assert!(is_lifecycle_path(&root, ".bram/.bram-port"));
        assert!(is_lifecycle_path(&root, ".bram/worklist-drafts/x.md"));
        assert!(is_lifecycle_path(
            &root,
            ".bram/bram-traces/hook-events.log"
        ));
        assert!(!is_lifecycle_path(&root, "resources/.bram-port")); // state-dir: literal ok (the retired name, under test)
        assert!(!is_lifecycle_path(&root, ".bram"));
        assert!(!is_lifecycle_path(&root, ".bramx/.bram-port"));
        assert!(is_worklist_draft(&root, ".bram/worklist-drafts/x.md"));
        assert!(!is_worklist_draft(&root, ".bram/worklist-drafts/sub/x.md"));
        assert!(!is_worklist_draft(&root, "resources/worklist-drafts/x.md")); // state-dir: literal ok (the retired name, under test)
        assert!(is_worklist_citation(
            &root,
            ".bram/worklist-citations/x.json"
        ));
        assert!(is_coordination_file(&root, ".bram/.worklist-intent.json"));
        assert!(is_coordination_file(&root, ".bram/.worklist-result.json"));
        // The retired name, under test.
        let old_intent = concat!("resources", "/.worklist-intent.json");
        assert!(!is_coordination_file(&root, old_intent));
        assert!(is_worklist_rel(&root, ".bram/worklist.json"));
        assert!(!is_worklist_rel(&root, "resources/worklist.json")); // state-dir: literal ok (the retired name, under test)
        assert!(subagent_worklist_write_denied(
            &root,
            Some(".bram/worklist.json"),
            "a1"
        ));
        assert!(!subagent_worklist_write_denied(
            &root,
            Some("resources/worklist.json"), // state-dir: literal ok (the retired name, under test)
            "a1"
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn project_root_walk_finds_the_nearest_dot_bram() {
        let root = managed("root-walk", ".bram");
        let sub = root.join("sub");
        let x = sub.join("x");
        std::fs::create_dir_all(&x).unwrap();
        // Only the parent is managed.
        assert_eq!(find_project_root(&x.to_string_lossy()), Some(root.clone()));
        // A pre-0.8.4 marker in the child manages nothing.
        std::fs::create_dir_all(sub.join("resources")).unwrap(); // state-dir: literal ok (the retired name, under test)
        std::fs::write(sub.join("resources").join(AUTH_LEAF), "{}").unwrap(); // state-dir: literal ok (the retired name, under test)
        assert_eq!(find_project_root(&x.to_string_lossy()), Some(root.clone()));
        // A nested `.bram/` instance is found before its parent.
        mark_dot_bram(&sub.join(".bram"));
        std::fs::write(sub.join(".bram").join(AUTH_LEAF), "{}").unwrap();
        assert_eq!(find_project_root(&x.to_string_lossy()), Some(sub.clone()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn decision_candidates_list_needs_no_item() {
        // guard-allows-decision-candidates-list: the running list needs no
        // item and no opt-out. Codex sends no `Write`; its patches are tested
        // in `every_provider_can_keep_the_decision_candidates_list`.
        let root = managed("decision-candidates", ".bram");
        let list = root.join(".bram/decision-candidates/c3e53d8b.md");
        let v = write_payload("claude-rs", &root, &list, "## A decision\n");
        assert_eq!(v.reason, "bram-lifecycle-channel");
        // The prefix is a folder inside the state folder, not a name anywhere.
        let elsewhere = root.join("decision-candidates/x.md");
        let v = write_payload("claude-rs", &root, &elsewhere, "x");
        assert_eq!(v.decision, "deny");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_unmanaged_without_the_marker() {
        let root = scratch("codex-unmanaged");
        mark_dot_bram(&root.join(".bram"));
        // The pre-0.8.4 marker manages nothing.
        std::fs::create_dir_all(root.join("resources")).unwrap(); // state-dir: literal ok (the retired name, under test)
        std::fs::write(root.join("resources").join(AUTH_LEAF), "{}").unwrap(); // state-dir: literal ok (the retired name, under test)
        let v = shadow_worklist_decision(
            "codex-rs",
            &serde_json::json!({
                "hook_event_name": "PreToolUse",
                "tool_name": "apply_patch",
                "tool_input": {"input": "*** Begin Patch\n*** Update File: app/x.txt\n@@\n-a\n+b\n*** End Patch\n"},
                "cwd": root.to_string_lossy(),
            }),
        )
        .unwrap();
        assert_eq!(
            (v.decision.as_str(), v.reason.as_str()),
            ("allow", "passed-checks")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn outbound_turn_frame_names_the_state_folder() {
        let root = scratch("outbound-dot-bram");
        let turns = root.join(".bram").join("outbound-turns");
        std::fs::create_dir_all(&turns).unwrap();
        std::fs::write(
            turns.join("7-turn.json"),
            serde_json::json!({"text": "fix it\n\njust do it."}).to_string(),
        )
        .unwrap();
        let frame =
            "Read and follow this Bram turn: @.bram/outbound-turns/7-turn.json (end of Bram turn)";
        assert_eq!(outbound_turn_text(&root, frame), "fix it\n\njust do it.");
        // A frame naming a folder that isn't the state folder reads nothing,
        // the pre-0.8.4 one included.
        let other = "Read and follow this Bram turn: @other/outbound-turns/7-turn.json";
        assert_eq!(outbound_turn_text(&root, other), "");
        let old_turns = root.join("resources").join("outbound-turns"); // state-dir: literal ok (the retired name, under test)
        std::fs::create_dir_all(&old_turns).unwrap();
        std::fs::copy(turns.join("7-turn.json"), old_turns.join("7-turn.json")).unwrap();
        let old = "Read and follow this Bram turn: @resources/outbound-turns/7-turn.json"; // state-dir: literal ok (the retired name, under test)
        assert_eq!(outbound_turn_text(&root, old), "");
        let _ = std::fs::remove_dir_all(&root);
    }
}

// freestyle-mode-host (decision 2026-11-22): the user's mode record is the
// host's alone.
/// Held by a test while it points the process-wide BRAM_USER_STATE_DIR at its
/// own folder: tests share one process and run in parallel.
#[cfg(test)]
pub(crate) static USER_STATE_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[cfg(test)]
mod user_mode_record_tests {
    use super::{
        bash_names_user_mode_record, is_user_mode_record, shadow_worklist_decision_for,
        write_edit_branch, USER_STATE_ENV,
    };
    use serde_json::json;

    #[test]
    fn the_mode_record_is_refused_to_every_agent_write_surface() {
        let dir = std::env::temp_dir().join(format!("bram-user-state-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let _env = USER_STATE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("BRAM_USER_STATE_DIR", &dir);
        let record = dir.join("folders.json");
        let record_s = record.to_string_lossy().into_owned();

        // Recognition: the record by path, with quotes, and not its neighbors.
        assert!(is_user_mode_record(&record_s));
        assert!(is_user_mode_record(&format!("\"{}\"", record_s)));
        assert!(!is_user_mode_record(
            &dir.join("other.json").to_string_lossy()
        ));
        assert!(!is_user_mode_record("/some/project/.bram/worklist.json"));
        assert!(!is_user_mode_record(""));

        // Shell spellings: absolute, tilde and $HOME forms; a plain read of
        // something else is not a hit.
        assert!(bash_names_user_mode_record(&format!(
            "jq . x > {}",
            record_s
        )));
        assert!(bash_names_user_mode_record(
            "echo '{}' >> ~/.bram/folders.json"
        ));
        assert!(bash_names_user_mode_record(
            "cp a \"$HOME/.bram/folders.json\""
        ));
        assert!(!bash_names_user_mode_record("git status"));

        // A fired violation on the Claude Write surface.
        let payload = json!({ "tool_input": { "file_path": record_s } });
        let v = write_edit_branch("claude", &payload, "Write");
        assert_eq!(v.decision, "deny");
        assert_eq!(v.reason, "host-owned-mode-record");
        assert!(v.message.contains("an agent never does"));

        // And on Codex's surfaces and OpenCode's patch, in a folder Bram doesn't
        // manage (`dir` has no marker), as a freestyle folder is.
        let patch = format!(
            "*** Begin Patch\n*** Update File: {}\n@@\n-x\n+y\n*** End Patch\n",
            record_s
        );
        let moved = format!(
            "*** Begin Patch\n*** Update File: a\n*** Move to: {}\n*** End Patch\n",
            record_s
        );
        let judge = |caller: &str, tool: &str, input: serde_json::Value| {
            let payload =
                json!({ "tool_name": tool, "tool_input": input, "cwd": dir.to_string_lossy() });
            shadow_worklist_decision_for("codex-rs", caller, &payload).unwrap()
        };
        let mcp = json!({ "path": record_s, "content": "{}" });
        for v in [
            judge("codex-rs", "apply_patch", json!({ "command": patch })),
            judge("codex-rs", "apply_patch", json!({ "command": moved })),
            judge("opencode-rs", "apply_patch", json!({ "input": patch })),
            judge(
                "codex-rs",
                "Bash",
                json!({ "command": format!("echo x > {record_s}") }),
            ),
            judge("codex-rs", "mcp__fs__write_file", mcp.clone()),
        ] {
            assert_eq!(v.decision, "deny");
            assert!(v.reason.starts_with("host-owned-mode-record"));
        }
        // Reading it, and writing something else there, are not Bram's business.
        for v in [
            judge("codex-rs", "mcp__fs__read_file", mcp),
            judge(
                "codex-rs",
                "Bash",
                json!({ "command": format!("cat {record_s}") }),
            ),
            judge("codex-rs", "Bash", json!({ "command": "rm stale.txt" })),
        ] {
            assert_eq!(v.decision, "allow");
        }

        std::env::remove_var("BRAM_USER_STATE_DIR");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// --- calls that used to slip past, or were refused wrongly ---------------------
#[cfg(test)]
mod guard_gap_tests {
    use super::*;
    use serde_json::json;

    // A managed project whose board has one proposed item covering `app/a.txt`.
    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("bram-gap-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("app")).unwrap();
        test_make_state_dir(&root).unwrap();
        std::fs::create_dir_all(root.join(".bram/worklist-drafts")).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        std::fs::write(root.join("app/a.txt"), "a\n").unwrap();
        board(
            &root,
            json!([{"id": "i1", "status": "proposed", "files": ["app/a.txt"]}]),
        );
        root
    }

    fn board(root: &Path, items: Value) {
        let doc = json!({"version": 1, "items": items}).to_string() + "\n";
        std::fs::write(root.join(WORKLIST_REL), doc).unwrap();
    }

    // One call as `provider`'s guard judges it (guard.rs picks the policy).
    fn decide(provider: &str, root: &Path, tool: &str, input: Value) -> ShadowVerdict {
        let policy = match provider {
            "codex-rs" => "codex-rs",
            "opencode-rs" if tool == "apply_patch" => "codex-rs",
            _ => "claude-rs",
        };
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": tool,
            "tool_input": input,
            "cwd": root.to_string_lossy(),
        });
        shadow_worklist_decision_for(policy, provider, &payload).unwrap()
    }

    fn patch(provider: &str, root: &Path, body: &str) -> ShadowVerdict {
        let text = format!("*** Begin Patch\n{}\n*** End Patch\n", body);
        decide(provider, root, "apply_patch", json!({ "input": text }))
    }

    #[test]
    fn a_patch_that_deletes_or_replaces_the_board_is_judged_like_an_edit() {
        let root = project("board-patch");
        let abs = root.join(WORKLIST_REL).to_string_lossy().into_owned();
        let old = std::fs::read_to_string(root.join(WORKLIST_REL)).unwrap();
        let old = old.trim_end();
        let applied = old
            .replace("proposed", "applied")
            .replace("\"version\":1", "\"version\":2");
        for provider in ["codex-rs", "opencode-rs"] {
            for header in [WORKLIST_REL, abs.as_str(), "./.bram/worklist.json"] {
                let update = |new: &str| {
                    let body = format!("*** Update File: {header}\n@@\n-{old}\n+{new}");
                    patch(provider, &root, &body)
                };
                for body in [
                    format!("*** Delete File: {header}"),
                    format!("*** Add File: {header}\n+{{\"version\":2,\"items\":[]}}"),
                ] {
                    let v = patch(provider, &root, &body);
                    assert_eq!(v.decision, "deny", "{provider} {body}");
                    assert!(v.message.contains("\"i1\" (status=proposed)"), "{body}");
                }
                let v = update(&applied);
                assert!(v.message.contains("\"i1\" (proposed->applied)"), "{header}");
                let grown = old.replace("app/a.txt", "app/b.txt");
                assert!(update(&grown).message.contains("stale base"), "{header}");
                // The ordinary edit: same items, next version.
                let good = grown.replace("\"version\":1", "\"version\":2");
                assert_eq!(update(&good).decision, "allow", "{provider} {header}");
            }
        }
        // The first board is still an Add.
        std::fs::remove_file(root.join(WORKLIST_REL)).unwrap();
        let first = r#"{"version":1,"items":[{"id":"n","status":"proposed","files":["x"]}]}"#;
        let v = patch("codex-rs", &root, &format!("*** Add File: {abs}\n+{first}"));
        assert_eq!(v.decision, "allow", "{}", v.message);
        let _ = std::fs::remove_dir_all(&root);
    }

    const PROVIDERS: [&str; 4] = ["claude-rs", "codex-rs", "opencode-rs", "antigravity-rs"];

    #[test]
    fn odd_spaces_and_line_endings_answer_like_ordinary_ones() {
        let empty = project("spaces-empty");
        board(&empty, json!([]));
        let covered = project("spaces-covered");
        let item = json!({"id": "i1", "status": "proposed", "begunAtMs": 1,
            "files": ["app/a.txt"]});
        board(&covered, json!([item]));
        let plain = [
            "git add app/a.txt",
            "git commit -m x",
            "git push",
            "git tag v1",
            "git branch x",
            "git stash",
            "git branch",
            "git branch -a",
            "git tag --list",
            "git stash list",
            "git status\ngit add app/a.txt",
            "git branch -a\necho ok",
        ];
        let odd = [
            "\r", "\u{b}", "\u{c}", "\u{85}", "\u{a0}", "\u{2003}", "\u{2028}", "\u{3000}",
        ];
        for root in [&empty, &covered] {
            for provider in PROVIDERS {
                let answer = |command: &str| {
                    decide(provider, root, "Bash", json!({ "command": command })).decision
                };
                for command in plain {
                    let want = answer(command);
                    let crlf = format!("{}\r\n", command.replace('\n', "\r\n"));
                    assert_eq!(answer(&crlf), want, "{provider} {crlf:?}");
                    for space in odd {
                        // After the command, and in place of each space: never
                        // looser.
                        for variant in [format!("{command}{space}"), command.replace(' ', space)] {
                            let got = answer(&variant);
                            assert!(got == want || got == "deny", "{provider} {variant:?}");
                        }
                    }
                }
                // The shell keeps these in one word, so each creates a ref.
                for space in odd {
                    for command in [
                        format!("git branch x{space}--list"),
                        format!("git tag x{space}-l"),
                        format!("git branch {space}y"),
                    ] {
                        if root == &empty {
                            assert_eq!(answer(&command), "deny", "{provider} {command:?}");
                        }
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_dir_all(&covered);
    }

    // Each form with the board empty and with a started item, and what the
    // guard takes the write's target to be (`None`: it can't say).
    #[test]
    fn a_write_is_refused_however_it_is_spelled() {
        let empty = project("forms-empty");
        board(&empty, json!([]));
        let covered = project("forms-covered");
        let item = json!({"id": "i1", "status": "proposed", "begunAtMs": 1,
            "files": ["app/a.txt"]});
        board(&covered, json!([item]));
        let file = Some("app/a.txt");
        let forms = [
            (r#"echo "$(git push)""#, None),
            (r#"echo "$(git commit -m x)""#, None),
            (r#"echo "$(rm app/a.txt)""#, None),
            (r#"echo "$(sed -i s/a/b/ app/a.txt)""#, None),
            (r#"echo "$(cp x app/a.txt)""#, None),
            (r#"echo "$(tee app/a.txt < x)""#, file),
            (r#"echo "$(echo x > app/a.txt)""#, file),
            (r#"echo "$(ls | xargs rm)""#, None),
            (r#"echo "a `git push`""#, None),
            (r#"echo "a $(echo "b $(git push)")""#, None),
            (r#"x="$(git push)""#, None),
            (
                "cat > /tmp/x <<E\n'\nE\necho \"$(git push)\"",
                Some("/tmp/x"),
            ),
            ("echo x >&app/a.txt", file),
            ("echo x >& app/a.txt", file),
            ("echo x >&'app/a.txt'", file),
            (r#""rm" app/a.txt"#, None),
            ("'rm' app/a.txt", None),
            (r#"r"m" app/a.txt"#, None),
            (r"r\m app/a.txt", None),
            (r"\rm app/a.txt", None),
            (r#"sudo "rm" app/a.txt"#, None),
            (r#""git" push"#, None),
            (r"g\it push", None),
            (r#"git -C "a b" "push""#, None),
            (r#""sed" "-i" s/a/b/ app/a.txt"#, None),
            (r#""tee" app/a.txt < x"#, file),
            (r"t\ee app/a.txt < x", file),
            (r#""bash" -c 'ls'"#, None),
            (r#""python3" -c "open('app/a.txt', 'w')""#, None),
            (r#""node" -e "fs.rmSync('app/a.txt')""#, None),
            ("dd if=x of=app/a.txt", file),
            ("dd if=x 'of=app/a.txt' bs=1", file),
            ("sudo -u me dd of=app/a.txt", file),
            ("dd if=x of=$F", None),
            // Lines the grammar can't read whole.
            (r#"echo ==; echo "$(git push)""#, None),
            ("\"rm\" app/a.txt\necho ==;", None),
            ("dd of=app/a.txt\necho ==;", None),
            ("echo ==; echo x >&app/a.txt", None),
        ];
        let deep = format!("{}\"rm\" app/a.txt", "ls && ".repeat(300));
        for (command, target) in forms.into_iter().chain([(deep.as_str(), None)]) {
            let found = match bash_write_targets(command) {
                BashWriteTarget::Paths(paths) => Some(paths.join(" ")),
                BashWriteTarget::Unknown => None,
            };
            assert_eq!(found.as_deref(), target, "{command}");
            for provider in PROVIDERS {
                let answer = |root| decide(provider, root, "Bash", json!({ "command": command }));
                let v = answer(&empty);
                assert_eq!(v.decision, "deny", "{provider} {command}");
                assert!(v.reason.starts_with("bash-write-no-coverage"), "{command}");
                assert_eq!(answer(&covered).decision, "allow", "{provider} {command}");
            }
        }
        for command in [
            r#"echo '$(git push)'"#,
            r#"echo "\$(git push)""#,
            r#"echo "git push; rm x > y""#,
            r#"echo "$(echo 'git push; rm x > y')""#,
            r#"echo "$(git log --grep "rm x")""#,
            r#"echo "$(git branch --show-current) $(git tag --list 'v*')""#,
            r#"echo "$(git branch --format '%(refname)' --sort "-committerdate")""#,
            r#"echo "$(date > /tmp/x) $(ls 2>/dev/null) $(ls >&2)""#,
            r#"grep "rm" a.md"#,
            r#"grep "\"rm\" x" a.md"#,
            r#"git log --grep "rm" -S'tee'"#,
            r#"git -C "a b" log "push""#,
            r#"gh issue view 1 --jq '"rm"'"#,
            r#""ls" -l"#,
            "ls # \"rm\" x >&y",
            "cat <<'E'\n\"$(git push)\" >&y\nE",
            "cat <<E\ndd of=x\nE",
            "dd if=a.md bs=1 count=4",
            "dd if=a.md of=/dev/null",
            "dd if=a.md of=/tmp/x",
            "echo dd of=x",
            "grep dd of=x",
            "ls 2>&1",
            "ls >&2",
            "ls 2>&-",
            "exec 3>&1 4>&3-",
            "ls >/dev/null 2>&1",
            "ls >&/dev/null",
            "ls >& /tmp/x",
            r"Get-ChildItem C:\r\m *>&1",
            r"if (Test-Path C:\x) { Get-Content .\rm.md }",
            "echo ==; echo '\"rm\" x'",
        ] {
            for provider in PROVIDERS {
                let v = decide(provider, &empty, "Bash", json!({ "command": command }));
                assert_eq!(v.decision, "allow", "{provider} {command}");
            }
        }
        // Only the plain form skips Claude's own prompt.
        for (command, reason) in [
            ("rm .bram/worklist-drafts/i1.md", "bram-lifecycle-channel"),
            (
                r#""rm" .bram/worklist-drafts/i1.md"#,
                "bram-lifecycle-named",
            ),
        ] {
            let v = decide("claude-rs", &empty, "Bash", json!({ "command": command }));
            assert_eq!(v.decision, "allow", "{command}");
            assert_eq!(v.reason, reason, "{command}");
        }
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_dir_all(&covered);
    }

    #[test]
    fn a_subagent_shell_write_to_the_board_is_refused_however_it_is_spelled() {
        let root = project("forms-subagent");
        let child = |provider: &str, command: &str| {
            let policy = match provider {
                "codex-rs" => "codex-rs",
                _ => "claude-rs",
            };
            let payload = json!({
                "hook_event_name": "PreToolUse",
                "tool_name": "Bash",
                "tool_input": { "command": command },
                "cwd": root.to_string_lossy(),
                "agent_id": "child",
            });
            shadow_worklist_decision_for(policy, provider, &payload).unwrap()
        };
        for provider in PROVIDERS {
            for command in [
                "(echo x > .bram/worklist.json)",
                "tee .bram/worklist.json < x",
                "echo x | tee -a app/a.txt .bram/worklist.json",
                "\"tee\" .bram/worklist-drafts/i1.md < x",
                "echo \"$(echo x > .bram/worklist.json)\"",
                "echo x >&.bram/worklist.json",
                "dd if=x of=.bram/worklist.json",
                "echo ==; (echo x > .bram/worklist.json)",
            ] {
                let v = child(provider, command);
                assert_eq!(v.reason, "subagent-worklist-write", "{provider} {command}");
            }
            for command in [
                "(echo x > app/a.txt)",
                "tee app/a.txt < .bram/worklist.json",
                "grep tee .bram/worklist.json > app/a.txt",
                "(cat .bram/worklist.json)",
            ] {
                let v = child(provider, command);
                assert_eq!(v.decision, "allow", "{provider} {command}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn no_mcp_tool_writes_the_board() {
        let root = project("board-mcp");
        let path = root.join(WORKLIST_REL).to_string_lossy().into_owned();
        let item = json!({"id": "i1", "status": "proposed", "files": ["app/a.txt"]});
        // A board every other check would pass.
        let good = json!({"version": 2, "items": [item]}).to_string();
        for provider in PROVIDERS {
            for (tool, input) in [
                ("write_file", json!({"path": path, "content": good})),
                ("write_file", json!({"path": path, "content": ""})),
                ("append_file", json!({"path": path, "content": good})),
                (
                    "edit_file",
                    json!({"path": path, "edits": [{"oldText": "absent", "newText": "x"}]}),
                ),
                ("write_file", json!({"path": path})),
            ] {
                let v = decide(provider, &root, &format!("mcp__fs__{tool}"), input);
                assert_eq!(
                    (v.decision.as_str(), v.reason.as_str()),
                    ("deny", "mcp-worklist-write"),
                    "{provider} {tool}"
                );
                assert!(v.message.contains("apply_patch"), "{}", v.message);
            }
            let draft = root.join(".bram/worklist-drafts/i1.md");
            let input = json!({"path": draft.to_string_lossy(), "content": "# Before"});
            let v = decide(provider, &root, "mcp__fs__write_file", input);
            assert_eq!(v.decision, "allow", "{provider} draft: {}", v.message);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn one_malformed_item_does_not_hide_the_others() {
        let root = project("board-malformed");
        let good = json!({"id": "i1", "status": "proposed", "files": ["app/a.txt"]});
        let broken = json!({"status": "proposed", "files": ["app/b.txt"]});
        let path = root.join(WORKLIST_REL).to_string_lossy().into_owned();
        for provider in ["claude-rs", "opencode-rs", "antigravity-rs"] {
            let write = |items: Value| {
                let content = json!({"version": 2, "items": items}).to_string();
                let input = json!({"file_path": path, "content": content});
                decide(provider, &root, "Write", input)
            };
            board(&root, json!([good, broken]));
            assert_eq!(write(json!([])).reason, "mechanical-worklist-change");
            let mut applied = good.clone();
            applied["status"] = json!("applied");
            let v = write(json!([applied]));
            assert_eq!(v.reason, "mechanical-worklist-change");
            // An item nobody can name is refused; repairing it is allowed.
            let v = write(json!([good, broken]));
            assert_eq!(v.reason, "worklist-item-no-id");
            let mut repaired = broken.clone();
            repaired["id"] = json!("i2");
            assert_eq!(write(json!([good, repaired])).reason, "worklist-author");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_patch_move_destination_needs_coverage() {
        let root = project("move");
        let mv = |provider: &str, from: &str, to: &str| {
            let body = format!("*** Update File: {from}\n*** Move to: {to}\n@@\n-a\n+b");
            patch(provider, &root, &body)
        };
        let abs = |rel: &str| root.join(rel).to_string_lossy().into_owned();
        for provider in ["codex-rs", "opencode-rs"] {
            let v = mv(provider, "app/a.txt", "app/new.txt");
            assert_eq!(v.decision, "deny");
            assert!(v.message.contains("app/new.txt is not covered"));
            for board in [WORKLIST_REL.to_string(), abs(WORKLIST_REL)] {
                assert_eq!(mv(provider, "app/a.txt", &board).decision, "deny");
                assert_eq!(mv(provider, &board, "app/a.txt").decision, "deny");
            }
        }
        // Both ends declared: the rename goes through.
        board(
            &root,
            json!([{"id": "i1", "status": "proposed", "files": ["app/a.txt", "app/new.txt"]}]),
        );
        for provider in ["codex-rs", "opencode-rs"] {
            assert_eq!(mv(provider, "app/a.txt", "app/new.txt").decision, "allow");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn git_options_before_the_verb_do_not_hide_a_write() {
        for cmd in [
            "git -C /repo commit -am x",
            "git -C . checkout -- f",
            "git -C \"/a b/repo\" reset --hard",
            "git -C $(git rev-parse --show-toplevel) add f",
            "git -c user.name=x commit -m y",
            "git --no-pager -C .. stash",
            "git --git-dir=/r/.git --work-tree /r restore f",
            "git status; git -C x push",
        ] {
            assert!(bash_writes(cmd), "must be a write: {cmd}");
        }
        for cmd in [
            "git -C /repo status",
            "git -C /repo log --oneline -5 -- commit",
            "git --no-pager diff",
            "git -C /repo branch --show-current",
            "git -c color.ui=false stash list",
            "git --version; ls add",
            "grep 'git -C x commit' notes.md",
        ] {
            assert!(!bash_writes(cmd), "must stay a read: {cmd}");
        }
        assert!(push_cmd("git -c a=b push"));
        assert!(push_cmd("git -C \"/a b\" push origin main"));
        assert!(!push_cmd("git -C push status"));

        let root = project("git-c");
        std::fs::remove_file(root.join(WORKLIST_REL)).unwrap();
        for provider in PROVIDERS {
            let input = json!({"command": "git -C . commit -am x"});
            assert_eq!(decide(provider, &root, "Bash", input).decision, "deny");
            let input = json!({"command": "git -C . status"});
            assert_eq!(decide(provider, &root, "Bash", input).decision, "allow");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_subagent_cannot_curl_any_route_that_changes_the_worklist() {
        let root = project("child-routes");
        let call = |provider: &str, path: &str, child: bool| {
            let mut payload = json!({
                "tool_name": "Bash",
                "tool_input": {"command": format!("curl -sS http://127.0.0.1:1{path}")},
                "cwd": root.to_string_lossy(),
            });
            if child {
                payload["agent_id"] = json!("agent-7");
            }
            let policy = match provider {
                "codex-rs" => "codex-rs",
                _ => "claude-rs",
            };
            shadow_worklist_decision_for(policy, provider, &payload).unwrap()
        };
        for provider in PROVIDERS {
            for route in [
                "/__worklist/end",
                "/__worklist/plan",
                "/__worklist/wait",
                "/__worklist/misaddressed",
                "/__worklist/drop",
                "/__worklist/clear-landed",
                "/__worklist/reorder",
                "/__sessions/suggest",
            ] {
                let v = call(provider, route, true);
                assert_eq!(v.reason, "subagent-lifecycle-call", "{provider} {route}");
                assert_eq!(call(provider, route, false).decision, "allow");
            }
            for route in ["/__search?q=x", "/__worklist/will-commit?ids=a"] {
                assert_eq!(call(provider, route, true).decision, "allow", "{route}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_withdrawn_approval_stops_mcp_edits_too() {
        let root = project("withdrawn-mcp");
        let write = |provider: &str, rel: &str| {
            let path = root.join(rel).to_string_lossy().into_owned();
            let input = json!({"path": path, "content": "x"});
            decide(provider, &root, "mcp__fs__write_file", input)
        };
        for provider in PROVIDERS {
            assert_eq!(write(provider, "app/a.txt").decision, "allow");
        }
        let withdrawn = json!({
            "atMs": now_ms() as i64,
            "ids": ["i1"],
            "reason": "interrupted",
            "source": "test",
        });
        let sidecar = state_path(&root, WITHDRAWN_APPROVAL_LEAF);
        std::fs::write(sidecar, withdrawn.to_string()).unwrap();
        assert!(active_withdrawn_approval(&root).is_some());
        for provider in PROVIDERS {
            let v = write(provider, "app/a.txt");
            assert_eq!(v.reason, "withdrawn-approval", "{provider}");
            // Prose for the item is still the agent's to write.
            let v = write(provider, ".bram/worklist-drafts/i1.md");
            assert_eq!(v.decision, "allow", "{provider}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_session_url_in_a_heredoc_message_is_found() {
        let url = "https://claude.ai/code/session_x";
        let root = project("heredoc-url");
        for provider in PROVIDERS {
            for command in [
                format!("git commit -m \"$(cat <<'EOF'\nSubject\n\nSession: {url}\nEOF\n)\""),
                format!("git commit -F - <<EOF\nSubject\n\n{url}\nEOF"),
                format!("cat > /tmp/m <<'EOF'\nS\n\n{url}\nEOF\ngit commit -F /tmp/m"),
            ] {
                let v = decide(provider, &root, "Bash", json!({ "command": command }));
                assert_eq!(v.decision, "deny", "{provider}: {command}");
                assert!(v.message.contains("agent session URL"), "{}", v.message);
            }
            // A clean heredoc message, and a file that only talks about both.
            for command in [
                "git commit -m \"$(cat <<'EOF'\nSubject\n\nBody\nEOF\n)\"".to_string(),
                format!("cat > /tmp/notes <<'EOF'\ngit commit leaks {url}\nEOF"),
            ] {
                let v = decide(provider, &root, "Bash", json!({ "command": command }));
                assert_eq!(v.decision, "allow", "{provider}: {command}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // Codex names its own cwd in the hook, a subfolder when it was started in one.
    #[test]
    fn codex_in_a_subfolder_is_judged_by_its_project() {
        let root = project("subfolder");
        let sub = root.join("app");
        let v = patch("codex-rs", &sub, "*** Update File: b.txt\n@@\n-a\n+b");
        assert_eq!(v.decision, "deny");
        assert!(
            v.message.contains("app/b.txt is not covered"),
            "{}",
            v.message
        );
        let v = patch("codex-rs", &sub, "*** Update File: a.txt\n@@\n-a\n+b");
        assert_eq!(v.decision, "allow", "{}", v.message);
        let board_patch = "*** Delete File: ../.bram/worklist.json";
        let v = patch("codex-rs", &sub, board_patch);
        assert_eq!(v.reason, "mechanical-worklist-change");
        for (rel, want) in [("app/b.txt", "deny"), ("app/a.txt", "allow")] {
            let input = json!({"path": root.join(rel).to_string_lossy(), "content": "x"});
            let v = decide("codex-rs", &sub, "mcp__fs__write_file", input);
            assert_eq!(v.decision, want, "{rel}: {}", v.message);
        }
        board(&root, json!([]));
        let v = decide("codex-rs", &sub, "Bash", json!({"command": "rm a.txt"}));
        assert_eq!(v.decision, "deny");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_patch_to_another_project_is_judged_by_that_projects_board() {
        let here = project("patch-here");
        let there = project("patch-there");
        let outside = std::env::temp_dir().join(format!("bram-gap-plain-{}", std::process::id()));
        let edit = |file: &Path| format!("*** Update File: {}\n@@\n-a\n+b", file.to_string_lossy());
        for provider in ["codex-rs", "opencode-rs"] {
            let v = patch(provider, &here, &edit(&there.join("app/b.txt")));
            assert_eq!(v.decision, "deny", "{provider}");
            let root_line = format!("resolved_project_root={}", there.display());
            assert!(v.message.contains(&root_line), "{}", v.message);
            let board_file = there.join(WORKLIST_REL);
            let v = patch(
                provider,
                &here,
                &format!("*** Delete File: {}", board_file.display()),
            );
            assert_eq!(v.reason, "mechanical-worklist-change", "{provider}");
            // Its board covers this one; and a file in no project is nobody's.
            for file in [there.join("app/a.txt"), outside.join("x.txt")] {
                let v = patch(provider, &here, &edit(&file));
                assert_eq!(v.decision, "allow", "{provider}: {}", v.message);
            }
        }
        // A direct edit authorized in this session's project carries over, as
        // it does for a Claude edit.
        let grant = json!({"kind": "direct-edit", "paths": ["*"], "issuedAtMs": now_ms()});
        std::fs::write(here.join(DIRECT_EDIT_REL), grant.to_string()).unwrap();
        let v = patch("codex-rs", &here, &edit(&there.join("app/b.txt")));
        assert_eq!(v.decision, "allow", "{}", v.message);
        let _ = std::fs::remove_dir_all(&here);
        let _ = std::fs::remove_dir_all(&there);
    }

    #[test]
    fn deleting_or_moving_an_issue_needs_an_item_on_every_provider() {
        let root = project("issue-verbs");
        board(&root, json!([]));
        for provider in PROVIDERS {
            let run = |command: &str| decide(provider, &root, "Bash", json!({"command": command}));
            for verb in [
                "delete 5",
                "transfer 5 o/r",
                "pin 5",
                "unpin 5",
                "lock 5",
                "unlock 5",
            ] {
                let v = run(&format!("gh issue {verb}"));
                assert_eq!(v.decision, "deny", "{provider} {verb}");
            }
            // Issue-only work with no repo change needs no item.
            for command in ["gh issue close 5", "gh issue reopen 5", "gh issue list"] {
                assert_eq!(run(command).decision, "allow", "{provider} {command}");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    // The trace's `reason=`: one search finds a refusal on every provider.
    #[test]
    fn a_refusal_has_the_same_reason_code_on_every_provider() {
        let root = project("reason-codes");
        board(&root, json!([]));
        for provider in PROVIDERS {
            let v = decide(provider, &root, "Bash", json!({"command": "rm app/a.txt"}));
            let code = v.reason.split(':').next().unwrap();
            assert_eq!(code, "bash-write-no-coverage", "{provider}");
            let v = if provider == "codex-rs" {
                patch(provider, &root, "*** Update File: app/a.txt\n@@\n-a\n+b")
            } else {
                let path = root.join("app/a.txt");
                let input = json!({"file_path": path.to_string_lossy(), "content": "b"});
                decide(provider, &root, "Write", input)
            };
            let code = v.reason.split(':').next().unwrap();
            assert_eq!(code, "no-coverage-no-opt-out", "{provider}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unsigned_forge_write_is_refused_outside_a_bram_project_too() {
        let root = std::env::temp_dir().join(format!("bram-gap-forge-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for provider in PROVIDERS {
            let run = |command: &str| decide(provider, &root, "Bash", json!({"command": command}));
            let v = run("gh issue comment 5 --body \"no signature\"");
            assert_eq!(v.reason, "crossboundary-unsigned", "{provider}");
            let v = run("git commit -m 'x https://claude.ai/code/session_x'");
            assert_eq!(v.reason, "no-session-url", "{provider}");
            // No Worklist here, so nothing else is refused.
            assert_eq!(run("git commit -m x").decision, "allow", "{provider}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_reminder_without_files_does_not_block_board_patches() {
        let root = project("reminder");
        let reminder = json!({"id": "reminder-after-release", "status": "proposed", "files": []});
        let i1 = json!({"id": "i1", "status": "proposed", "files": ["app/a.txt"]});
        board(&root, json!([i1, reminder]));
        let old = std::fs::read_to_string(root.join(WORKLIST_REL)).unwrap();
        let update = |items: Value| {
            let new = json!({"version": 2, "items": items});
            let body = format!(
                "*** Update File: {WORKLIST_REL}\n@@\n-{}\n+{new}",
                old.trim_end()
            );
            patch("codex-rs", &root, &body)
        };
        let i2 = |files: Value| json!({"id": "i2", "status": "proposed", "files": files});
        let v = update(json!([i1, reminder, i2(json!(["app/b.txt"]))]));
        assert_eq!(v.decision, "allow", "{}", v.message);
        // An ordinary item still has to say what it touches, whoever writes it.
        let v = update(json!([i1, reminder, i2(json!([]))]));
        assert!(v.message.contains("item i2: file"), "{}", v.message);
        for provider in ["claude-rs", "opencode-rs", "antigravity-rs"] {
            for (files, reason) in [
                (json!([]), "worklist-item-no-files"),
                (json!(["app/b.txt"]), "worklist-author"),
            ] {
                let doc = json!({"version": 2, "items": [i1, reminder, i2(files)]});
                let path = root.join(WORKLIST_REL).to_string_lossy().into_owned();
                let input = json!({"file_path": path, "content": doc.to_string()});
                let v = decide(provider, &root, "Write", input);
                assert_eq!(v.reason, reason, "{provider}: {}", v.message);
            }
        }
        // The reading of a patch that can't be rebuilt agrees.
        let added = "+ {\"id\": \"reminder-x\", \"status\": \"proposed\", \"files\": []},\n\
+ {\"id\": \"i3\", \"status\": \"proposed\", \"files\": [\"c\"]}";
        assert!(patch_adds_violating_draft_only(added).is_empty());
        assert!(!patch_adds_violating_draft_only(&added.replace("reminder-x", "x")).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_redirect_needs_no_space_before_it() {
        for command in [
            "echo x>src/a.js",
            "cat a>>b.md",
            "make 2>errors.log",
            "echo x>'my file.md'",
            "true && printf y>out.txt; ls",
            r#"echo "made: $(echo x>f)""#,
        ] {
            assert!(bash_writes(command), "{command}");
        }
        for command in [
            "make 2>&1 | tail",
            "ls nope 2>/dev/null",
            "x=$(ls nope 2>/dev/null); echo $x",
            "ls nope 2>/dev/null| wc -l",
            "ls nope 2>/dev/null; pwd",
            "ls>/dev/null 2>&1",
            "ls >/tmp/x; cat /tmp/x",
            "if ((n>3)); then echo big; fi",
            "echo $((a>b))",
            "[[ $a>$b ]] && echo later",
            r#"echo "$(node -p "a.map(x=>x.b)") $((a>b)) $(ls 2>/dev/null)""#,
            "awk '$1>3' data.txt",
            "ls # a->b, don't\nawk '$1>3' data.txt",
            "grep -n x a.rs # fn f()->u8",
            "cat <<'EOF'\nfn f()->u8 <b>don't</b>\nEOF",
            "python3 - <<'EOF'\nprint(3>2)\nEOF",
        ] {
            assert!(!bash_writes(command), "{command}");
        }
        // Discarding stderr is not the redirect that turns an issue comment
        // into a file write.
        assert!(forge_issue_only_write(
            "gh issue comment 5 --body-file /tmp/b.md 2>/dev/null"
        ));
        let root = project("glued-redirect");
        for provider in PROVIDERS {
            board(&root, json!([]));
            let v = decide(
                provider,
                &root,
                "Bash",
                json!({"command": "echo x>app/a.txt"}),
            );
            assert_eq!(v.decision, "deny", "{provider}");
            let payload = json!({
                "tool_name": "Bash",
                "tool_input": {"command": "echo {}>.bram/worklist.json"},
                "cwd": root.to_string_lossy(),
                "agent_id": "agent-7",
            });
            let policy = if provider == "codex-rs" {
                "codex-rs"
            } else {
                "claude-rs"
            };
            let v = shadow_worklist_decision_for(policy, provider, &payload).unwrap();
            assert_eq!(v.reason, "subagent-worklist-write", "{provider}");
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_mcp_write_to_a_path_with_a_space_needs_coverage() {
        let root = project("mcp path with a space");
        std::fs::write(root.join("app/My notes.md"), "n\n").unwrap();
        let abs = |rel: &str| root.join(rel).to_string_lossy().into_owned();
        for provider in PROVIDERS {
            let write = |path: String, content: &str| {
                let input = json!({"path": path, "content": content});
                decide(provider, &root, "mcp__fs__write_file", input)
            };
            // The project folder has the space, the file has it, or both; the
            // file is there, or is new.
            for rel in ["app/b.txt", "app/My notes.md", "app/New notes.md"] {
                assert_eq!(write(abs(rel), "x").decision, "deny", "{provider} {rel}");
            }
            assert_eq!(write(abs("app/a.txt"), "x").decision, "allow", "{provider}");
            let v = write(abs(WORKLIST_REL), "{}");
            assert_eq!(v.decision, "deny", "{provider}");
            // Prose is not a path, even when it opens with one.
            for prose in [
                "see app/b.txt for details",
                "first line\nsecond line",
                &format!("{} has a bug", abs("app/b.txt")),
            ] {
                let v = write(abs("app/a.txt"), prose);
                assert_eq!(v.decision, "allow", "{provider} {prose}: {}", v.message);
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_gh_api_comment_without_a_method_is_a_forge_write() {
        let api = "gh api repos/o/r/issues/5/comments";
        for args in [
            "-f body='unsigned'",
            "-fbody=unsigned",
            "--raw-field body=unsigned",
            "--field=body=unsigned",
            "-F body=@/tmp/b.md",
            "--input /tmp/b.json",
            "-XPOST -f body=unsigned",
            "--method=PATCH -f body=unsigned",
        ] {
            assert!(is_forge_write(&format!("{api} {args}")), "{args}");
        }
        for command in [
            format!("{api} --paginate --jq '.[].body'"),
            format!("{api} --method GET -f per_page=100"),
            format!("{api} -XGET -F per_page=100"),
            format!("{api}/1 -X DELETE"),
            format!("{api} | grep -f /tmp/patterns"),
            format!("{api} --jq '.[]' && gh api user -f x=y"),
            "gh api graphql -f query='{ viewer { login } }'".to_string(),
        ] {
            assert!(!is_forge_write(&command), "{command}");
        }
    }

    #[test]
    fn a_signed_literal_body_is_read_whole() {
        let root = project("literal-body");
        let signed = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/o/r):\n\nBody text";
        assert!(body_is_signed(signed, &root));
        let check = |command: &str| crossboundary_signature_verdict(command, &root).0;
        for command in [
            // The quote may come after `body=`, or before it.
            format!("gh api repos/o/r/issues/5/comments -f body=\"{signed}\""),
            format!("gh api -X POST repos/o/r/issues/5/comments --raw-field=body=\"{signed}\""),
            // A flag named in a title is prose.
            format!("gh issue create --title \"The -m flag breaks\" --body \"{signed}\""),
            format!("gh issue create --title 'say --body x' --body \"{signed}\""),
        ] {
            assert_eq!(check(&command), "signed", "{command}");
        }
        for command in [
            "gh api repos/o/r/issues/5/comments -f body=\"no signature\"",
            "gh issue create --title \"The -m flag\" --body \"no signature\"",
        ] {
            assert_eq!(check(command), "unsigned", "{command}");
        }
        // The same rule for the file-naming flags.
        assert_eq!(
            input_file_arg("gh api x -f t=\"the --input flag\" --input /tmp/a.json").as_deref(),
            Some("/tmp/a.json")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_provider_can_keep_the_decision_candidates_list() {
        let root = project("candidates");
        board(&root, json!([]));
        let rel = ".bram/decision-candidates/s1.md";
        for provider in ["codex-rs", "opencode-rs"] {
            let v = patch(
                provider,
                &root,
                &format!("*** Add File: {rel}\n+## Settled"),
            );
            assert_eq!(v.decision, "allow", "{provider}: {}", v.message);
            // Not the approval record, which the Claude list also holds.
            let v = patch(
                provider,
                &root,
                &format!("*** Update File: {AUTH_REL}\n@@\n-{{}}\n+x"),
            );
            assert_eq!(v.decision, "deny", "{provider}");
        }
        std::fs::create_dir_all(root.join(".bram/decision-candidates")).unwrap();
        for provider in PROVIDERS {
            let input = json!({"path": root.join(rel).to_string_lossy(), "content": "x"});
            let v = decide(provider, &root, "mcp__fs__write_file", input);
            assert_eq!(v.decision, "allow", "{provider}: {}", v.message);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_notebook_edit_needs_coverage_like_any_edit() {
        let root = project("notebook");
        let edit = |rel: &str| {
            let input =
                json!({"notebook_path": root.join(rel).to_string_lossy(), "new_source": "x"});
            decide("claude-rs", &root, "NotebookEdit", input)
        };
        let v = edit("app/n.ipynb");
        assert_eq!(v.decision, "deny");
        assert!(v.message.contains("app/n.ipynb"), "{}", v.message);
        board(
            &root,
            json!([{"id": "i1", "status": "proposed", "files": ["app/n.ipynb"]}]),
        );
        assert_eq!(edit("app/n.ipynb").decision, "allow");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn powershell_calls_are_judged_like_bash() {
        let root = project("powershell");
        let run = |tool: &str, command: &str| {
            decide("claude-rs", &root, tool, json!({ "command": command }))
        };
        let writes = [
            r"Set-Content -Path app\a.txt -Value hi",
            r"set-content app\a.txt hi",
            "'hi' | Out-File app\\a.txt",
            "Get-ChildItem app | ForEach-Object { Remove-Item $_ }",
            "$f = New-Item app/b.txt",
            r"cd 'C:\x\'; Copy-Item a b",
            r"del app\a.txt",
            "Remove-Item Env:A, app/a.txt",
            "Remove-Item Env:A; Remove-Item app/a.txt",
            "ni app/b.txt",
            "'hi' > app\\a.txt",
            "rm app/a.txt",
            "git commit -m x",
            "if ($?) { git commit -m x }",
        ];
        let reads = [
            r"Get-Content app\a.txt",
            "Get-ChildItem app -Recurse | Select-String 'Remove-Item'",
            "Select-String Set-Content app/a.txt",
            "cargo test 2>$null",
            "git status *> $null",
            "$p = Get-Process; $p.Count -gt 5",
            "Write-Output 'del x; rm y'",
            r"& 'C:\Program Files\x\run.exe' --copy",
            "Remove-Item Env:BRAM_PORT -ErrorAction SilentlyContinue; cargo test",
            "foreach ($n in 'A','B') { Remove-Item \"Env:$n\" }",
        ];
        for command in reads {
            let v = run("PowerShell", command);
            assert_eq!(v.decision, "allow", "{command}: {}", v.message);
        }
        // An item covers a file: allowed. None does: refused by name.
        for command in writes {
            let v = run("PowerShell", command);
            assert_eq!(v.decision, "allow", "{command}: {}", v.message);
        }
        board(&root, json!([]));
        for command in writes {
            let v = run("PowerShell", command);
            assert_eq!(v.decision, "deny", "{command}");
            assert!(v.message.contains("PowerShell blocked"), "{}", v.message);
        }
        for command in reads {
            let v = run("PowerShell", command);
            assert_eq!(v.decision, "allow", "{command}: {}", v.message);
        }
        // Codex on Windows sends PowerShell as Bash. Short names stay other
        // shells' own words there, and a mention is not a command.
        for provider in ["claude-rs", "codex-rs", "opencode-rs", "antigravity-rs"] {
            let bash = |command: &str| {
                decide(provider, &root, "Bash", json!({ "command": command })).decision
            };
            assert_eq!(bash("Set-Content app/a.txt hi"), "deny", "{provider}");
            assert_eq!(bash("rg Set-Content app"), "allow", "{provider}");
            assert_eq!(bash("sc query"), "allow", "{provider}");
        }
        let v = run("PowerShell", "gh issue comment 5 --repo o/r --body 'hi'");
        assert_eq!(v.decision, "deny");
        assert!(v.reason.starts_with("crossboundary"), "{}", v.reason);
        // Claude's own permission question is never skipped for PowerShell.
        let v = run(
            "PowerShell",
            r"Set-Content .bram\worklist-drafts\x.md hi; Remove-Item app",
        );
        assert_eq!(v.reason, "bram-lifecycle-named");
        // A subagent can't write the Worklist through it either.
        let v = decide_child(&root, r"Set-Content -Path .bram\worklist.json -Value '{}'");
        assert_eq!(v.reason, "subagent-worklist-write", "{}", v.message);
        let _ = std::fs::remove_dir_all(&root);
    }

    fn decide_child(root: &Path, command: &str) -> ShadowVerdict {
        let payload = json!({
            "hook_event_name": "PreToolUse",
            "tool_name": "PowerShell",
            "tool_input": { "command": command },
            "cwd": root.to_string_lossy(),
            "agent_id": "child",
        });
        shadow_worklist_decision_for("claude-rs", "claude-rs", &payload).unwrap()
    }

    #[test]
    fn a_forge_write_is_judged_by_its_own_command() {
        let root = project("own-command");
        let signed = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/o/r):\n\nBody text";
        std::fs::write(root.join("x.md"), signed).unwrap();
        std::fs::write(root.join("a;b.md"), signed).unwrap();
        std::fs::write(root.join("bare.md"), "no signature").unwrap();
        let refused = |command: &str| forge_refusal(command, &root).map(|(reason, _)| reason);
        for command in [
            "gh issue comment 5 --body-file x.md; echo done".to_string(),
            "gh issue comment 5 --body-file x.md&& echo done".to_string(),
            "(gh issue comment 5 --body-file x.md)".to_string(),
            "url=$(gh issue comment 5 -F x.md); echo $url".to_string(),
            "gh issue comment 5 --body-file 'a;b.md' 2>&1 | tail -1".to_string(),
            "gh issue comment 5 --body-file \"a;b.md\"; echo".to_string(),
            "gh gist create x.md; echo done".to_string(),
            format!("git commit -m \"unsigned\" && gh issue comment 5 --body \"{signed}\""),
            format!("gh issue comment 5 --body \"{signed}\" && git commit -m \"unsigned\""),
            "git commit -m \"then gh issue comment\" && gh issue comment 5 -F x.md".to_string(),
            "# it's posted below\ngh issue comment 5 -F x.md".to_string(),
        ] {
            assert_eq!(refused(&command), None, "{command}");
        }
        for command in [
            format!("git commit -m \"{signed}\" && gh issue comment 5 --body unsigned"),
            format!("git commit -m \"{signed}\"; gh issue comment 5 -b \"unsigned\""),
            "gh issue comment 5 -F x.md && gh issue comment 6 --body unsigned".to_string(),
            "gh issue comment 6 --body unsigned\ngh issue comment 5 -F x.md".to_string(),
            "gh issue comment 5 -F x.md; gh issue comment 6 -F bare.md".to_string(),
            "u=$(gh issue comment 5 -F x.md; gh issue comment 6 --body unsigned)".to_string(),
            "u=\"$(gh issue create --body unsigned)\"".to_string(),
            "gh issue comment 5 -F x.md; `gh issue comment 6 --body unsigned`".to_string(),
            "gh issue comment 5 -F x.md; gh issue comment 6 2>&1 --body unsigned".to_string(),
            "gh issue comment 5 -F x.md; gh issue comment 6 <<EOF --body unsigned\nEOF".to_string(),
        ] {
            assert_eq!(
                refused(&command).as_deref(),
                Some("crossboundary-unsigned"),
                "{command}"
            );
        }
        assert!(gh_body_at_match("gh issue view 5; other --body @x").is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_forge_write_on_a_line_the_reader_struggles_with_is_still_checked() {
        let root = project("hard-lines");
        let signed = "Jon's Claude (main thread, Opus 5) speaking from the Bram project (github.com/o/r):\n\nBody text";
        std::fs::write(root.join("x.md"), signed).unwrap();
        let refused = |command: &str| forge_refusal(command, &root).map(|(reason, _)| reason);
        let (post, ok) = (
            "gh issue comment 6 --body unsigned",
            "gh issue comment 5 -F x.md",
        );
        for command in [
            // The grammar can't read these, so they are judged whole.
            format!("echo ==; {post}"),
            format!("$x = @{{ a = 1 }}; {post}"),
            format!("{post}; echo it's"),
            // The library reads the two lines as one command.
            format!("ls | head -5\n{post} 2>&1"),
            format!("{ok} | ls | head -5\ngh issue comment 6 >f --body unsigned >g"),
            // Quoting and substitutions around the command's name.
            format!("`true`{post}; {ok}"),
            format!("X=$'a\\'' {post}$'b\\''; {ok}"),
            // To bash the CR is part of the line.
            format!("gh issue comment 6 \r --body unsigned; {ok}"),
        ] {
            assert_eq!(
                refused(&command).as_deref(),
                Some("crossboundary-unsigned"),
                "{command}"
            );
        }
        for levels in [40, 500, 5_000] {
            let (open, close) = ("$(".repeat(levels), ")".repeat(levels));
            for command in [
                format!("echo {open}ls{close}; {post}; {ok}"),
                format!("echo {open}{post}{close}; {ok}"),
                format!("{}{post}; {ok}", "ls && ".repeat(levels)),
            ] {
                let want = if levels < 200 {
                    "crossboundary-unsigned"
                } else {
                    "forge-line-too-complex"
                };
                assert_eq!(refused(&command).as_deref(), Some(want), "{levels}");
            }
        }
        assert_eq!(refused(&format!("{}ls", "ls && ".repeat(500))), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}

// guard-fits-the-request-file: the pending-request gate and the route a
// refusal names, for all four callers.
#[cfg(test)]
mod request_file_tests {
    use super::*;

    const CALLERS: [&str; 4] = ["claude-rs", "codex-rs", "opencode-rs", "antigravity-rs"];
    const HELD: &str = r#"{"nonce":"n1","route":"worklist-commit","body":{}}"#;

    fn managed(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("bram-request-file-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("app")).expect("create scratch dir");
        crate::guard_policy::test_make_state_dir(&root).unwrap();
        std::fs::write(root.join(AUTH_REL), "{}").unwrap();
        root
    }

    /// The policy `guard.rs` gives each caller's call.
    fn decide(
        caller: &str,
        root: &Path,
        tool: &str,
        input: Value,
        agent_id: &str,
    ) -> ShadowVerdict {
        let policy = match (caller, tool) {
            ("codex-rs", _) | ("opencode-rs", "apply_patch") => "codex-rs",
            _ => "claude-rs",
        };
        let mut payload = serde_json::json!({
            "tool_name": tool,
            "tool_input": input,
            "cwd": root.to_string_lossy(),
        });
        if !agent_id.is_empty() {
            payload["agent_id"] = agent_id.into();
        }
        shadow_worklist_decision_for(policy, caller, &payload).unwrap()
    }

    /// Each way `caller` can write the request file.
    fn intent_writes(caller: &str, root: &Path) -> Vec<(&'static str, Value)> {
        let path = root
            .join(WORKLIST_INTENT_REL)
            .to_string_lossy()
            .into_owned();
        let shell = serde_json::json!({"command": "echo '{}' > .bram/.worklist-intent.json"});
        let mcp = serde_json::json!({"path": path, "content": "{}"});
        let mut out = vec![("Bash", shell), ("mcp__fs__write_file", mcp)];
        if caller == "codex-rs" {
            let patch =
                "*** Begin Patch\n*** Add File: .bram/.worklist-intent.json\n+{}\n*** End Patch";
            out.push(("apply_patch", serde_json::json!({ "command": patch })));
        } else {
            out.push((
                "Write",
                serde_json::json!({"file_path": path, "content": "{}"}),
            ));
            out.push((
                "Edit",
                serde_json::json!({"file_path": path, "old_string": "n1", "new_string": "n2"}),
            ));
        }
        out
    }

    #[test]
    fn a_pending_request_is_protected_for_the_callers_that_use_the_file() {
        for caller in CALLERS {
            let root = managed(&format!("pending-{caller}"));
            let intent = root.join(WORKLIST_INTENT_REL);
            std::fs::write(&intent, HELD).unwrap();
            let protected = matches!(caller, "codex-rs" | "antigravity-rs");
            for (tool, input) in intent_writes(caller, &root) {
                let v = decide(caller, &root, tool, input, "");
                if protected {
                    assert_eq!(v.reason, "intent-pending", "{caller} {tool}");
                    assert!(
                        v.message.contains("(route=worklist-commit, nonce=n1, age="),
                        "{}",
                        v.message
                    );
                } else {
                    assert_eq!(v.decision, "allow", "{caller} {tool}: {}", v.reason);
                }
            }
            // Reads stay allowed.
            for (tool, input) in [
                (
                    "Bash",
                    serde_json::json!({"command": "cat .bram/.worklist-intent.json"}),
                ),
                (
                    "mcp__fs__read_file",
                    serde_json::json!({"path": intent.to_string_lossy()}),
                ),
            ] {
                let v = decide(caller, &root, tool, input, "");
                assert_eq!(v.decision, "allow", "{caller} {tool}: {}", v.reason);
            }
            // A subagent's lifecycle call is refused as that first.
            let commit = format!("echo '{HELD}' > .bram/.worklist-intent.json");
            let v = decide(
                caller,
                &root,
                "Bash",
                serde_json::json!({ "command": commit }),
                "agent-7",
            );
            assert_eq!(v.reason, "subagent-lifecycle-call", "{caller}");
            // A request past the limit can be replaced.
            std::fs::File::options()
                .write(true)
                .open(&intent)
                .and_then(|f| f.set_modified(std::time::UNIX_EPOCH))
                .unwrap();
            for (tool, input) in intent_writes(caller, &root) {
                let v = decide(caller, &root, tool, input, "");
                assert_eq!(v.decision, "allow", "{caller} {tool}: {}", v.reason);
            }
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_waiting_request_is_protected_by_what_a_command_writes() {
        let commit =
            r#"{"route":"worklist-commit","body":{"message":"See .bram/worklist-drafts/a.md"}}"#;
        let request = format!("echo '{commit}' > .bram/.worklist-intent.json");
        let heredoc =
            format!("cat > .bram/.worklist-intent.json <<'EOF'\n{commit}\nEOF\ncat .bram/x");
        let draft = "cat > .bram/worklist-drafts/a.md <<'EOF'\n# Before\nAgents run `echo x > .bram/.worklist-intent.json`.\nEOF";
        let moved = "echo x > /tmp/r.json && mv /tmp/r.json .bram/.worklist-intent.json";
        for caller in ["codex-rs", "antigravity-rs"] {
            let root = managed(&format!("target-{caller}"));
            std::fs::write(root.join(WORKLIST_INTENT_REL), HELD).unwrap();
            let reason = |command: &str| {
                let input = serde_json::json!({ "command": command });
                let v = decide(caller, &root, "Bash", input, "");
                (v.decision == "deny").then_some(v.reason)
            };
            for command in [request.as_str(), &heredoc, moved] {
                assert_eq!(
                    reason(command).as_deref(),
                    Some("intent-pending"),
                    "{caller}: {command}"
                );
            }
            assert_eq!(reason(draft), None, "{caller}");
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_worklist_state_refusal_names_a_route_the_caller_has() {
        let old = r#"{"version":1,"items":[{"id":"a","status":"proposed","files":["app/x"]}]}"#;
        let new = r#"{"version":2,"items":[]}"#;
        for caller in CALLERS {
            let root = managed(&format!("route-{caller}"));
            let wl = root.join(WORKLIST_REL);
            std::fs::write(&wl, format!("{old}\n")).unwrap();
            let path = wl.to_string_lossy().into_owned();
            let patch = format!(
                "*** Begin Patch\n*** Update File: {WORKLIST_REL}\n@@\n-{old}\n+{new}\n*** End Patch\n"
            );
            let mut calls = vec![(
                "mcp__fs__write_file",
                serde_json::json!({ "path": path }),
                "mcp-worklist-write",
            )];
            if matches!(caller, "codex-rs" | "opencode-rs") {
                calls.push((
                    "apply_patch",
                    serde_json::json!({ "command": patch }),
                    "mechanical-worklist-change",
                ));
            }
            if caller != "codex-rs" {
                calls.push((
                    "Write",
                    serde_json::json!({"file_path": path, "content": new}),
                    "mechanical-worklist-change",
                ));
            }
            for (tool, input, reason) in calls {
                let v = decide(caller, &root, tool, input, "");
                assert_eq!(v.reason, reason, "{caller} {tool}");
                let msg = &v.message;
                if matches!(caller, "codex-rs" | "antigravity-rs") {
                    assert!(
                        msg.contains("write .bram/.worklist-intent.json as {\"nonce\":\"<unique>\",\"route\":\"worklist-mutate\",\"body\":{\"op\":"),
                        "{msg}"
                    );
                    assert!(!msg.contains("curl"), "{msg}");
                    assert!(!msg.contains("/__worklist/"), "{msg}");
                } else {
                    assert!(msg.contains("/__worklist/mutate"), "{msg}");
                    assert!(!msg.contains(WORKLIST_INTENT_LEAF), "{msg}");
                    if reason == "mechanical-worklist-change" {
                        assert!(msg.contains("Example: curl -4 -sS -X POST"), "{msg}");
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    #[test]
    fn a_wrong_signature_version_is_answered_from_the_sidecar() {
        let command = "gh issue comment 5 --repo judell/bram --body \"Jon's Claude (Bram 0.0.1, main thread, Opus 5, macOS, Tuck) speaking from the Bram project (github.com/judell/bram):\n\nBody.\"";
        for caller in CALLERS {
            let root = managed(&format!("version-{caller}"));
            std::fs::write(
                root.join(".bram").join(".bram-port.json"),
                r#"{"version":"9.9.9"}"#,
            )
            .unwrap();
            let v = decide(
                caller,
                &root,
                "Bash",
                serde_json::json!({ "command": command }),
                "",
            );
            assert_eq!(v.reason, "crossboundary-stale-version:0.0.1", "{caller}");
            assert!(
                v.message.ends_with(
                    "Sign with \"Bram 9.9.9\" (`.bram/.bram-port.json` holds that version), and retry."
                ),
                "{}",
                v.message
            );
            assert!(!v.message.contains("/__app-info"), "{}", v.message);
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

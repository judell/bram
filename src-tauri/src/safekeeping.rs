//! Settings › Safekeeping (worklist item `settings-safekeeping`): copy a
//! repo's untracked files, and Bram's history in its state folder, to a
//! folder the user names (a OneDrive or iCloud folder, say). Modeled on Bram
//! Studio's Copy to safekeeping (`~/bram-studio/serve_media.py`, the
//! "Safekeeping" section).
//!
//! - **The folder is the user's, not the project's:** one record in the
//!   user's Bram folder (`~/.bram/safekeeping.json`). Each repo copies into
//!   `<folder>/<repo folder name>/`, laid out as the repo is, so one synced
//!   folder holds every repo.
//! - **What goes:** git's untracked files that aren't ignored, and the state
//!   folder (`.bram/`) but its traces and its top-level dot files, which are
//!   runtime state (ports, pids, claims). Ignored build output
//!   (`node_modules`, `target`) can be rebuilt, so it stays.
//! - **How:** a file whose copy has the same size and modification time is
//!   skipped; nothing in the copy is ever deleted; one copy runs at a time; a
//!   file lands under a temporary name and is renamed, so a half copy never
//!   sits where a good one was.
//! - **No database snapshot:** Studio copies its project database with a
//!   SQLite backup; here a database is copied as a file, side files
//!   included. Ignored files, where local databases usually sit, aren't
//!   copied, and the state folder holds none (Jon, 2026-12-08: "ok cut it").

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

/// The record's file name in the user's Bram folder.
pub(crate) const RECORD_LEAF: &str = "safekeeping.json";
/// State-folder subfolders that stay behind: traces are large, rotated, and
/// diagnostic rather than history.
const STATE_SKIP_DIRS: &[&str] = &["bram-traces", "startup-traces"];
/// Runtime files at the state folder's top level that have no leading dot,
/// so the dot-file rule misses them (judell/bram#530 item 4): the port
/// publisher's lock, and the Claude settings rewritten at every launch.
const STATE_SKIP_FILES: &[&str] = &["bram-port.lock", "claude-statusline-settings.json"];
/// The most failures a copy reports by name; the count covers the rest.
const FAILED_NAMED_MAX: usize = 20;

static RUNNING: AtomicBool = AtomicBool::new(false);

/// `~/.bram/safekeeping.json`: the folder, and each repo's last copy, keyed
/// as `folder_mode_key` keys a folder.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Record {
    #[serde(default)]
    pub folder: String,
    #[serde(default)]
    pub repos: BTreeMap<String, LastCopy>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LastCopy {
    /// The repo's copy folder, `<folder>/<repo folder name>`.
    pub to: String,
    pub at_ms: i64,
    /// Files considered, files copied (the rest were already safe), bytes copied.
    pub files: u64,
    pub copied: u64,
    pub bytes: u64,
    #[serde(default)]
    pub failed_count: u64,
    /// `<path>: <error>`, at most FAILED_NAMED_MAX of them.
    #[serde(default)]
    pub failed: Vec<String>,
}

/// GET /__safekeeping: what Settings › Safekeeping shows.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct View {
    pub folder: String,
    pub folder_exists: bool,
    pub copy_path: String,
    /// The last copy, only when it went to `copy_path` (a copy made before
    /// the folder changed isn't this folder's).
    pub last: Option<LastCopy>,
    /// A kept file isn't in the copy as it is now. None when there's no copy.
    pub changed_since: Option<bool>,
    pub running: bool,
    /// Why this folder can't take copies (inside the repo, say), in words.
    pub problem: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FolderRequest {
    #[serde(default)]
    pub folder: String,
    /// Make the folder: the page's "Make the folder" button.
    #[serde(default)]
    pub create: bool,
}

pub(crate) fn read_record(path: &Path) -> Record {
    std::fs::read(path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Record>(&b).ok())
        .unwrap_or_default()
}

pub(crate) fn write_record(path: &Path, record: &Record) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(record).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

/// A folder as typed: trimmed, `~` expanded, and absolute. Empty means no
/// folder (Save with an empty box clears it).
pub(crate) fn expand_folder(typed: &str, home: Option<&Path>) -> Result<String, String> {
    expand_folder_on(typed, home, cfg!(windows))
}

/// `expand_folder` with the platform as a parameter, so both rules are tested
/// everywhere (safekeeping-paths-on-windows). On Windows a Git Bash spelling
/// (`/c/Users/…`) becomes `C:/Users/…`: left as typed, Windows reads it from
/// the current drive's root and the copy lands in `C:\c\Users\…`. On the Mac
/// `/c/…` is a real path, so it stays.
pub(crate) fn expand_folder_on(
    typed: &str,
    home: Option<&Path>,
    windows: bool,
) -> Result<String, String> {
    let t = typed.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    let expanded = if t == "~" || t.starts_with("~/") || t.starts_with("~\\") {
        let Some(home) = home else {
            return Err("Your home folder is unknown here, so give the full path".into());
        };
        let rest = t[1..].trim_start_matches(['/', '\\']);
        join_like(&home.to_string_lossy(), rest)
    } else if windows {
        git_bash_to_drive(t)
    } else {
        t.to_string()
    };
    // `starts_with('/')` keeps a Unix-shaped path absolute on Windows too.
    if !(Path::new(&expanded).is_absolute()
        || expanded.starts_with('/')
        || is_drive_path(&expanded))
    {
        return Err("Give a full path, such as ~/OneDrive/Bram".into());
    }
    let trimmed = expanded.trim_end_matches(['/', '\\']);
    Ok(if trimmed.is_empty() || trimmed.ends_with(':') {
        expanded
    } else {
        trimmed.to_string()
    })
}

/// `C:\…` or `C:/…`, whatever the platform.
fn is_drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// `/c/Users/…` (or `/c`) as `C:/Users/…`; anything else unchanged.
fn git_bash_to_drive(p: &str) -> String {
    match crate::guard_policy::msys_drive_path(p) {
        // A bare `D:` means the current folder on that drive.
        Some(drive) if drive.len() == 2 => drive + "/",
        Some(path) => path,
        None => p.to_string(),
    }
}

/// `base` + `rest`, joined with `base`'s own separator (`\` if it has one,
/// else `/`), and `rest`'s separators made to match, so a path never mixes
/// them (`/elsewhere/OneDrive\repo` was the case).
fn join_like(base: &str, rest: &str) -> String {
    let sep = if base.contains('\\') { '\\' } else { '/' };
    let base = base.trim_end_matches(['/', '\\']);
    if rest.is_empty() {
        return if base.is_empty() {
            sep.to_string()
        } else {
            base.to_string()
        };
    }
    let rest: String = rest
        .chars()
        .map(|c| if c == '/' || c == '\\' { sep } else { c })
        .collect();
    format!("{}{}{}", base, sep, rest)
}

/// A path for comparison: `\` folded to `/`, no trailing slash, a drive
/// letter lowercased, and Git Bash's `/c/…` read as `c:/…`.
fn fold(p: &str) -> String {
    let mut s = p.replace('\\', "/");
    while s.len() > 1 && s.ends_with('/') {
        s.pop();
    }
    let b = s.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b'/' {
        s = format!("{}:{}", (b[1] as char).to_ascii_lowercase(), &s[2..]);
    } else if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        s = format!("{}{}", (b[0] as char).to_ascii_lowercase(), &s[1..]);
    }
    s
}

/// The repo's copy folder: `<folder>/<repo folder name>`.
pub(crate) fn copy_path(folder: &str, root: &Path) -> String {
    if folder.is_empty() {
        return String::new();
    }
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "repo".into());
    join_like(folder, &name)
}

/// Why a folder can't take this repo's copies, or None. The copy must not
/// land in the repo (it would copy itself), the repo must not be the copy
/// folder (a folder of `~` with the repo at `~/repo`), and another project
/// that's still there must not have its copy at the same path.
pub(crate) fn folder_problem(folder: &str, root: &Path) -> Option<String> {
    let record = crate::safekeeping_record_path()
        .map(|p| read_record(&p))
        .unwrap_or_default();
    folder_problem_in(folder, root, &record, crate::home_dir().as_deref(), |p| {
        Path::new(p).is_dir()
    })
}

/// A path as it is on disk, folded for comparison. One that isn't there is
/// only folded.
fn on_disk(p: &str) -> String {
    let pb = PathBuf::from(p);
    let c = pb.canonicalize().map(crate::strip_unc_prefix).unwrap_or(pb);
    fold(&c.to_string_lossy())
}

/// `folder_problem` with the record, the home folder and the "is this folder
/// there" test as parameters, so tests never read the user's record.
fn folder_problem_in(
    folder: &str,
    root: &Path,
    record: &Record,
    home: Option<&Path>,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    let root_s = fold(&root.to_string_lossy());
    let f = on_disk(folder);
    let copy = copy_path(folder, root);
    let dest = on_disk(&copy);
    if crate::scope_rest(&f, &root_s).is_some() {
        return Some("The safekeeping folder can't be inside this repo".into());
    }
    if crate::scope_rest(&root_s, &dest).is_some() {
        return Some(
            "That folder would put the copy on top of this repo. Choose a folder that holds copies, such as ~/OneDrive/Bram".into(),
        );
    }
    let own = on_disk(&root.to_string_lossy());
    let (other, _) = record
        .repos
        .iter()
        .find(|(key, last)| on_disk(&last.to) == dest && on_disk(key) != own && exists(key))?;
    let shown = |p: &str| {
        let s = crate::title_path_with_home(Path::new(p), home);
        // Windows leaves `\` below the `~/`; don't mix the two.
        if cfg!(windows) && s.starts_with("~/") {
            s.replace('\\', "/")
        } else {
            s
        }
    };
    // No closing period: the page adds one.
    Some(format!(
        "{} already holds the copy of {}. Choose another folder, or rename this project's folder",
        shown(&copy),
        shown(other)
    ))
}

fn push_file(out: &mut Vec<(PathBuf, String)>, abs: PathBuf, rel: String) {
    let Ok(meta) = std::fs::symlink_metadata(&abs) else {
        return;
    };
    if !meta.is_file() {
        return; // symlinks and anything else stay out
    }
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if name == ".DS_Store" {
        return;
    }
    out.push((abs, rel));
}

fn walk(dir: &Path, rel: &str, top: bool, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if top
            && (name.starts_with('.')
                || STATE_SKIP_DIRS.contains(&name.as_str())
                || STATE_SKIP_FILES.contains(&name.as_str()))
        {
            continue;
        }
        let child_rel = format!("{rel}/{name}");
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(&e.path(), &child_rel, false, out);
        } else {
            push_file(out, e.path(), child_rel);
        }
    }
}

/// Every file a copy takes, as (absolute path, path within the repo with
/// `/` separators), sorted by the latter.
pub(crate) fn keep_files(root: &Path, state_dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let git = crate::hidden_command("git")
        .arg("-C")
        .arg(root)
        .args(["ls-files", "-z", "--others", "--exclude-standard"])
        .output();
    if let Ok(o) = git {
        if o.status.success() {
            for rel in o.stdout.split(|b| *b == 0).filter(|r| !r.is_empty()) {
                // git separates with `/` on every platform, so a backslash
                // here is part of a file's name.
                let rel = String::from_utf8_lossy(rel).to_string();
                push_file(&mut out, root.join(&rel), rel);
            }
        }
    }
    let state_rel = state_dir
        .strip_prefix(root)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| {
            state_dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| ".bram".into())
        });
    walk(state_dir, &state_rel, true, &mut out);
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out.dedup_by(|a, b| a.1 == b.1);
    out
}

fn mtime(meta: &std::fs::Metadata) -> Option<SystemTime> {
    meta.modified().ok()
}

fn close(a: SystemTime, b: SystemTime) -> bool {
    let d = a
        .duration_since(b)
        .or_else(|_| b.duration_since(a))
        .unwrap_or(Duration::ZERO);
    d < Duration::from_millis(1)
}

/// Already safe: the copy has the source's modification time (a copy
/// stamps it) and the same size. A folder that rounds times gets its files
/// copied again, never missed.
fn unchanged(src: &Path, dst: &Path) -> bool {
    let (Ok(s), Ok(d)) = (std::fs::metadata(src), std::fs::metadata(dst)) else {
        return false;
    };
    let (Some(sm), Some(dm)) = (mtime(&s), mtime(&d)) else {
        return false;
    };
    close(sm, dm) && s.len() == d.len()
}

fn copy_one(src: &Path, dst: &Path) -> std::io::Result<u64> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let src_time = std::fs::metadata(src)?.modified()?;
    let mut tmp_name = dst.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".bram-safekeeping-tmp");
    let tmp = dst.with_file_name(tmp_name);
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(src, &tmp)?;
    // The copy takes the source's read-only mark. Windows needs a writable
    // file to stamp a time on, and to rename over later; elsewhere a handle
    // opened for reading can stamp.
    #[cfg(windows)]
    {
        let mut perms = std::fs::metadata(&tmp)?.permissions();
        perms.set_readonly(false);
        std::fs::set_permissions(&tmp, perms)?;
    }
    std::fs::File::options()
        .read(true)
        .write(cfg!(windows))
        .open(&tmp)?
        .set_modified(src_time)?;
    std::fs::rename(&tmp, dst)?;
    Ok(std::fs::metadata(dst)?.len())
}

/// Copies every file not already safe into `dest`. Never deletes there.
pub(crate) fn copy_all(files: &[(PathBuf, String)], dest: &Path) -> LastCopy {
    let mut out = LastCopy {
        to: dest.to_string_lossy().to_string(),
        files: files.len() as u64,
        ..Default::default()
    };
    for (src, rel) in files {
        let dst = dest.join(rel);
        if unchanged(src, &dst) {
            continue;
        }
        match copy_one(src, &dst) {
            Ok(n) => {
                out.copied += 1;
                out.bytes += n;
            }
            Err(e) => {
                out.failed_count += 1;
                if out.failed.len() < FAILED_NAMED_MAX {
                    out.failed.push(format!("{rel}: {e}"));
                }
            }
        }
    }
    out
}

/// Something a copy into `dest` would copy: the test `copy_all` uses, so a
/// file with an old date, a deleted copy, or a copy another repo wrote over
/// all count.
pub(crate) fn changed_since(files: &[(PathBuf, String)], dest: &Path) -> bool {
    files
        .iter()
        .any(|(src, rel)| !unchanged(src, &dest.join(rel)))
}

/// Claims the one copy slot; false when a copy is already running.
pub(crate) fn try_begin() -> bool {
    RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_ok()
}

pub(crate) fn finish() {
    RUNNING.store(false, Ordering::SeqCst);
}

pub(crate) fn is_running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_folder_handles_home_and_refuses_relative() {
        let home = Path::new("/Users/x");
        assert_eq!(expand_folder("  ", Some(home)).unwrap(), "");
        assert_eq!(
            expand_folder("~/OneDrive/Bram/", Some(home)).unwrap(),
            "/Users/x/OneDrive/Bram"
        );
        assert_eq!(expand_folder("~", Some(home)).unwrap(), "/Users/x");
        assert!(expand_folder("OneDrive/Bram", Some(home)).is_err());
        assert!(expand_folder("~/x", None).is_err());
    }

    #[test]
    fn expand_folder_translates_git_bash_only_on_windows() {
        assert_eq!(
            expand_folder_on("/c/Users/Jon/backup/", None, true).unwrap(),
            "C:/Users/Jon/backup"
        );
        assert_eq!(expand_folder_on("/d", None, true).unwrap(), "D:/");
        assert_eq!(
            expand_folder_on("/c/Users/Jon/backup", None, false).unwrap(),
            "/c/Users/Jon/backup"
        );
        // A longer first segment is a plain Unix path on either platform.
        assert_eq!(expand_folder_on("/cd/x", None, true).unwrap(), "/cd/x");
        assert_eq!(
            expand_folder_on("C:\\Users\\Jon\\Keep\\", None, false).unwrap(),
            "C:\\Users\\Jon\\Keep"
        );
    }

    #[test]
    fn expand_folder_joins_with_the_home_folders_separator() {
        let home = Path::new("C:\\Users\\Jon");
        assert_eq!(
            expand_folder_on("~/OneDrive/Bram", Some(home), true).unwrap(),
            "C:\\Users\\Jon\\OneDrive\\Bram"
        );
        assert_eq!(
            expand_folder_on("~", Some(home), true).unwrap(),
            "C:\\Users\\Jon"
        );
    }

    #[test]
    fn copy_path_joins_with_the_folders_separator() {
        let root = Path::new("/a/repo");
        assert_eq!(
            copy_path("C:\\Users\\Jon\\OneDrive", root),
            "C:\\Users\\Jon\\OneDrive\\repo"
        );
        assert_eq!(
            copy_path("C:/Users/Jon/OneDrive", root),
            "C:/Users/Jon/OneDrive/repo"
        );
    }

    #[test]
    fn fold_reads_windows_spellings_alike() {
        assert_eq!(fold("C:\\Users\\Jon\\"), "c:/Users/Jon");
        assert_eq!(fold("/c/Users/Jon"), "c:/Users/Jon");
        assert_eq!(fold("c:/Users/Jon"), "c:/Users/Jon");
        assert!(crate::scope_rest(
            &fold("C:\\Users\\Jon\\repo\\keep"),
            &fold("/c/Users/Jon/repo")
        )
        .is_some());
        assert!(crate::scope_rest("/a/repo2", "/a/repo").is_none());
    }

    /// `folder_problem` against an empty record.
    fn place_problem(folder: &str, root: &Path) -> Option<String> {
        folder_problem_in(folder, root, &Record::default(), None, |_| false)
    }

    #[test]
    fn folder_problem_refuses_inside_and_on_top_of_the_repo() {
        let root = Path::new("/nonexistent-safekeeping-test/repo");
        assert!(place_problem("/nonexistent-safekeeping-test/repo/keep", root).is_some());
        assert!(place_problem("/nonexistent-safekeeping-test", root).is_some());
        assert!(place_problem("/elsewhere/OneDrive", root).is_none());
        assert_eq!(
            copy_path("/elsewhere/OneDrive", root),
            "/elsewhere/OneDrive/repo"
        );
    }

    fn record_of(repos: &[(&str, &str)]) -> Record {
        Record {
            folder: String::new(),
            repos: repos
                .iter()
                .map(|(key, to)| {
                    let last = LastCopy {
                        to: to.to_string(),
                        ..Default::default()
                    };
                    (key.to_string(), last)
                })
                .collect(),
        }
    }

    #[test]
    fn folder_problem_refuses_another_projects_copy_and_names_both() {
        let record = record_of(&[("/nowhere/x/a/site", "/nowhere/x/OneDrive/Bram/site")]);
        let problem = folder_problem_in(
            "/nowhere/x/OneDrive/Bram",
            Path::new("/nowhere/x/b/site"),
            &record,
            Some(Path::new("/nowhere/x")),
            |_| true,
        );
        assert_eq!(
            problem.as_deref(),
            Some("~/OneDrive/Bram/site already holds the copy of ~/a/site. Choose another folder, or rename this project's folder")
        );
    }

    #[test]
    fn folder_problem_allows_when_the_other_folder_is_gone() {
        let record = record_of(&[("/nowhere/a/site", "/nowhere/keep/site")]);
        let root = Path::new("/nowhere/b/site");
        let problem = folder_problem_in("/nowhere/keep", root, &record, None, |_| false);
        assert_eq!(problem, None);
    }

    #[test]
    fn folder_problem_allows_the_projects_own_earlier_copy() {
        let record = record_of(&[
            ("/nowhere/b/site", "/nowhere/keep/site"),
            // Another project, copying somewhere else.
            ("/nowhere/a/other", "/nowhere/keep/other"),
        ]);
        let root = Path::new("/nowhere/b/site");
        let problem = folder_problem_in("/nowhere/keep", root, &record, None, |_| true);
        assert_eq!(problem, None);
    }

    #[test]
    fn folder_problem_reads_windows_spellings_as_one_path() {
        let record = record_of(&[("C:/Users/Jon/a/site", "C:\\Users\\Jon\\Keep\\site")]);
        for folder in ["/c/Users/Jon/Keep", "c:\\Users\\Jon\\Keep\\"] {
            let other = Path::new("C:/Users/Jon/b/site");
            // `file_name` splits on `\` only on Windows, so roots use `/`.
            let problem = folder_problem_in(folder, other, &record, None, |_| true);
            assert!(problem.is_some(), "{folder}");
            let own = Path::new("/c/Users/Jon/a/site");
            let problem = folder_problem_in(folder, own, &record, None, |_| true);
            assert_eq!(problem, None, "{folder}");
        }
    }

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Self {
            let d = std::env::temp_dir().join(format!("bram-safekeeping-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&d).unwrap();
            Scratch(d)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn copies_untracked_and_state_skips_traces_and_never_deletes() {
        let tmp = Scratch::new();
        let root = tmp.path().join("repo");
        let state = root.join(".bram");
        std::fs::create_dir_all(state.join("worklist-history")).unwrap();
        std::fs::create_dir_all(state.join("bram-traces")).unwrap();
        std::fs::write(state.join("worklist-history/1.md"), "h").unwrap();
        std::fs::write(state.join("bram-traces/t.log"), "t").unwrap();
        std::fs::write(state.join(".bram-port"), "1").unwrap();
        std::fs::write(state.join("bram-port.lock"), "").unwrap();
        std::fs::write(state.join("claude-statusline-settings.json"), "{}").unwrap();
        // Not a git repo here: only the state folder is listed.
        let files = keep_files(&root, &state);
        let rels: Vec<&str> = files.iter().map(|f| f.1.as_str()).collect();
        assert_eq!(rels, vec![".bram/worklist-history/1.md"]);

        let dest = tmp.path().join("keep/repo");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("old.txt"), "mine").unwrap();
        let first = copy_all(&files, &dest);
        assert_eq!((first.files, first.copied, first.failed_count), (1, 1, 0));
        assert!(dest.join("old.txt").is_file(), "never deletes in the copy");
        let second = copy_all(&files, &dest);
        assert_eq!(second.copied, 0, "an unchanged file is skipped");
        assert!(!changed_since(&files, &dest));
    }

    #[test]
    fn changed_since_compares_with_the_copy_not_the_clock() {
        let tmp = Scratch::new();
        let (src, dest) = (tmp.path().join("repo"), tmp.path().join("keep/repo"));
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.txt"), "a").unwrap();
        let mut files = vec![(src.join("a.txt"), "a.txt".to_string())];
        assert!(changed_since(&files, &dest), "nothing is copied yet");
        copy_all(&files, &dest);
        assert!(!changed_since(&files, &dest));
        // Moved in with an old date, as mv and unzip leave it.
        std::fs::write(src.join("old.txt"), "old").unwrap();
        std::fs::File::options()
            .write(true)
            .open(src.join("old.txt"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000))
            .unwrap();
        files.push((src.join("old.txt"), "old.txt".to_string()));
        assert!(changed_since(&files, &dest), "an old date is still new");
        copy_all(&files, &dest);
        assert!(!changed_since(&files, &dest));
        // A same-named repo copied over this one's file (C10-1).
        std::fs::write(dest.join("a.txt"), "the other repo's").unwrap();
        assert!(changed_since(&files, &dest));
        copy_all(&files, &dest);
        std::fs::remove_dir_all(&dest).unwrap();
        assert!(changed_since(&files, &dest), "the copy was deleted");
    }

    #[test]
    fn a_read_only_file_is_copied() {
        let tmp = Scratch::new();
        let src = tmp.path().join("locked.txt");
        std::fs::write(&src, "x").unwrap();
        let mut perms = std::fs::metadata(&src).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&src, perms).unwrap();
        let dest = tmp.path().join("keep");
        let files = vec![(src, "locked.txt".to_string())];
        let out = copy_all(&files, &dest);
        assert_eq!((out.copied, out.failed_count), (1, 0), "{:?}", out.failed);
        assert_eq!(copy_all(&files, &dest).copied, 0, "its time was stamped");
        assert_eq!(std::fs::read_dir(&dest).unwrap().count(), 1, "no stray");
    }

    #[cfg(unix)]
    #[test]
    fn a_name_with_a_backslash_is_kept() {
        let tmp = Scratch::new();
        let ok = std::process::Command::new("git")
            .args(["init", "-q"])
            .arg(tmp.path())
            .status()
            .unwrap()
            .success();
        assert!(ok);
        std::fs::write(tmp.path().join("a\\b.txt"), "x").unwrap();
        let files = keep_files(tmp.path(), &tmp.path().join(".bram"));
        let rels: Vec<&str> = files.iter().map(|f| f.1.as_str()).collect();
        assert_eq!(rels, vec!["a\\b.txt"]);
    }
}

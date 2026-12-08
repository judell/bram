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
//! - **SQLite:** a database is copied with `VACUUM INTO`, a consistent
//!   snapshot rather than its raw bytes, and its `-wal`, `-shm` and
//!   `-journal` files are left out.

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
    /// A kept file is newer than the last copy. None when there's no copy.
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
    let t = typed.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    let expanded = if t == "~" || t.starts_with("~/") || t.starts_with("~\\") {
        let Some(home) = home else {
            return Err("Your home folder is unknown here, so give the full path".into());
        };
        let rest = t[1..].trim_start_matches(['/', '\\']);
        if rest.is_empty() {
            home.to_path_buf()
        } else {
            home.join(rest)
        }
    } else {
        PathBuf::from(t)
    };
    // `starts_with('/')` keeps a Unix-shaped path absolute on Windows too.
    if !(expanded.is_absolute() || t.starts_with('/')) {
        return Err("Give a full path, such as ~/OneDrive/Bram".into());
    }
    let s = expanded.to_string_lossy().to_string();
    let trimmed = s.trim_end_matches(['/', '\\']);
    Ok(if trimmed.is_empty() {
        s
    } else {
        trimmed.to_string()
    })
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

fn within(inner: &str, outer: &str) -> bool {
    inner == outer || inner.starts_with(&format!("{}/", outer.trim_end_matches('/')))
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
    Path::new(folder).join(name).to_string_lossy().to_string()
}

/// Why a folder can't take this repo's copies, or None. The copy must not
/// land in the repo (it would copy itself), and the repo must not be the
/// copy folder (a folder of `~` with the repo at `~/repo`).
pub(crate) fn folder_problem(folder: &str, root: &Path) -> Option<String> {
    if folder.is_empty() {
        return None;
    }
    let root_s = fold(&root.to_string_lossy());
    let canon = |p: &str| {
        let pb = PathBuf::from(p);
        let c = pb.canonicalize().map(crate::strip_unc_prefix).unwrap_or(pb);
        fold(&c.to_string_lossy())
    };
    let f = canon(folder);
    let dest = canon(&copy_path(folder, root));
    if within(&f, &root_s) {
        return Some("The safekeeping folder can't be inside this repo".into());
    }
    if within(&root_s, &dest) {
        return Some(
            "That folder would put the copy on top of this repo. Choose a folder that holds copies, such as ~/OneDrive/Bram".into(),
        );
    }
    None
}

fn is_sqlite_sidecar(name: &str) -> bool {
    name.ends_with("-wal") || name.ends_with("-shm") || name.ends_with("-journal")
}

fn is_sqlite(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 16];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .map(|_| &head == b"SQLite format 3\0")
        .unwrap_or(false)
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
    if is_sqlite_sidecar(&name) {
        // A database's sidecar goes only when there's no database beside it.
        let base = name
            .trim_end_matches("-wal")
            .trim_end_matches("-shm")
            .trim_end_matches("-journal");
        if abs.with_file_name(base).is_file() {
            return;
        }
    }
    out.push((abs, rel));
}

fn walk(dir: &Path, rel: &str, top: bool, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if top && (name.starts_with('.') || STATE_SKIP_DIRS.contains(&name.as_str())) {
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
                let rel = String::from_utf8_lossy(rel).replace('\\', "/");
                out.push((root.join(&rel), rel));
            }
            out.retain(|(abs, _)| abs.is_file());
            let git_files: Vec<_> = std::mem::take(&mut out);
            for (abs, rel) in git_files {
                push_file(&mut out, abs, rel);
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
/// stamps it), and for a plain file the same size. A database's snapshot
/// differs in size, so only its time counts. A folder that rounds times gets
/// its files copied again, never missed.
fn unchanged(src: &Path, dst: &Path, db: bool) -> bool {
    let (Ok(s), Ok(d)) = (std::fs::metadata(src), std::fs::metadata(dst)) else {
        return false;
    };
    let (Some(sm), Some(dm)) = (mtime(&s), mtime(&d)) else {
        return false;
    };
    close(sm, dm) && (db || s.len() == d.len())
}

fn copy_one(src: &Path, dst: &Path, db: bool) -> std::io::Result<u64> {
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let src_time = std::fs::metadata(src)?.modified()?;
    let mut tmp_name = dst.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".bram-safekeeping-tmp");
    let tmp = dst.with_file_name(tmp_name);
    let _ = std::fs::remove_file(&tmp);
    if db {
        let conn = rusqlite::Connection::open_with_flags(
            src,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(std::io::Error::other)?;
        conn.execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])
            .map_err(std::io::Error::other)?;
    } else {
        std::fs::copy(src, &tmp)?;
    }
    std::fs::File::options()
        .write(true)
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
        let db = is_sqlite(src);
        if unchanged(src, &dst, db) {
            continue;
        }
        match copy_one(src, &dst, db) {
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

/// A kept file changed after the last copy began.
pub(crate) fn changed_since(files: &[(PathBuf, String)], at_ms: i64) -> bool {
    let at = SystemTime::UNIX_EPOCH + Duration::from_millis(at_ms.max(0) as u64);
    files.iter().any(|(p, _)| {
        std::fs::metadata(p)
            .ok()
            .and_then(|m| mtime(&m))
            .map_or(false, |t| t > at)
    })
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
    fn fold_reads_windows_spellings_alike() {
        assert_eq!(fold("C:\\Users\\Jon\\"), "c:/Users/Jon");
        assert_eq!(fold("/c/Users/Jon"), "c:/Users/Jon");
        assert_eq!(fold("c:/Users/Jon"), "c:/Users/Jon");
        assert!(within(
            &fold("C:\\Users\\Jon\\repo\\keep"),
            &fold("/c/Users/Jon/repo")
        ));
        assert!(!within("/a/repo2", "/a/repo"));
    }

    #[test]
    fn folder_problem_refuses_inside_and_on_top_of_the_repo() {
        let root = Path::new("/nonexistent-safekeeping-test/repo");
        assert!(folder_problem("/nonexistent-safekeeping-test/repo/keep", root).is_some());
        assert!(folder_problem("/nonexistent-safekeeping-test", root).is_some());
        assert!(folder_problem("/elsewhere/OneDrive", root).is_none());
        assert_eq!(
            copy_path("/elsewhere/OneDrive", root),
            "/elsewhere/OneDrive/repo"
        );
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
        assert!(!changed_since(&files, unix_ms_now() + 60_000));
    }

    #[test]
    fn a_database_is_copied_as_a_snapshot_without_its_sidecars() {
        let tmp = Scratch::new();
        let root = tmp.path().join("repo");
        let state = root.join(".bram");
        std::fs::create_dir_all(state.join("data")).unwrap();
        let db = state.join("data/x.db");
        {
            let c = rusqlite::Connection::open(&db).unwrap();
            c.execute_batch(
                "PRAGMA journal_mode=WAL; CREATE TABLE t(a); INSERT INTO t VALUES (7);",
            )
            .unwrap();
            assert!(
                state.join("data/x.db-wal").is_file(),
                "WAL mode keeps a sidecar"
            );
            let files = keep_files(&root, &state);
            let rels: Vec<&str> = files.iter().map(|f| f.1.as_str()).collect();
            assert_eq!(rels, vec![".bram/data/x.db"]);
            let dest = tmp.path().join("keep/repo");
            let out = copy_all(&files, &dest);
            assert_eq!((out.copied, out.failed_count), (1, 0), "{:?}", out.failed);
        }
        let copy =
            rusqlite::Connection::open(tmp.path().join("keep/repo/.bram/data/x.db")).unwrap();
        let a: i64 = copy.query_row("SELECT a FROM t", [], |r| r.get(0)).unwrap();
        assert_eq!(a, 7);
    }

    fn unix_ms_now() -> i64 {
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }
}

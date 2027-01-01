//! Finding, moving and opening the session-groups database.

use super::{
    append_bram_trace_line, bram_trace_enabled, encode_path_for_filename, project_root,
    worklist_state,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

// state-mirror-store-and-ledger: the phase-A shadow db for worklist
// lifecycle state, one per project, same project-key derivation as
// search_index_db_path above, and the same folder: session groups are stored
// here and nowhere else, and the cache folder it used to be in may be cleared.
pub(crate) fn worklist_state_db_path<R: tauri::Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let data = app.path().app_local_data_dir().ok()?;
    let root = project_root(Some(app))?;
    let name = format!("{}.db", encode_path_for_filename(&root));
    let dir = data.join(WORKLIST_STATE_DIR);
    let _ = std::fs::create_dir_all(&dir);
    let Ok(cache) = app.path().app_cache_dir() else {
        return Some(dir.join(name));
    };
    let old = cache.join(WORKLIST_STATE_DIR);
    let (path, error) = worklist_state_db_for_run(&old, &dir, &name, |a, b| std::fs::rename(a, b));
    if let Some(e) = error {
        append_bram_trace_line(
            app,
            "state-mirror",
            &format!("op=error stage=move-from-cache detail={}", e),
        );
    }
    Some(path)
}

pub(crate) const WORKLIST_STATE_DIR: &str = "worklist-state";

// SQLite's side files first and the database last, so a database in the new
// place means everything arrived.
const DB_FILE_SUFFIXES: [&str; 3] = ["-wal", "-shm", ""];

// Which file this run uses, decided on the first call. A later retry could
// switch databases while the old one is being written, losing those writes, so
// a failed move waits for the next launch. The lock also keeps two threads from
// moving at once.
fn worklist_state_db_for_run(
    old: &Path,
    new: &Path,
    name: &str,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> (PathBuf, Option<std::io::Error>) {
    static DECIDED: Mutex<BTreeMap<PathBuf, PathBuf>> = Mutex::new(BTreeMap::new());
    let mut decided = DECIDED.lock().unwrap_or_else(|e| e.into_inner());
    let target = new.join(name);
    if let Some(path) = decided.get(&target) {
        return (path.clone(), None);
    }
    let (path, error) = match move_worklist_state_db(old, new, name, rename) {
        Ok(()) => (target.clone(), None),
        Err(e) => (old.join(name), Some(e)),
    };
    decided.insert(target, path.clone());
    (path, error)
}

// Move a project's database from `old` to `new`, unless `new` has one. A rename
// that fails (`old` on another disk) becomes a copy. An error means `new` has no
// database and the one in `old` is still the one to use.
fn move_worklist_state_db(
    old: &Path,
    new: &Path,
    name: &str,
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    if new.join(name).exists() || !old.join(name).exists() {
        return Ok(());
    }
    let mut moved = Vec::new();
    for suffix in DB_FILE_SUFFIXES {
        let file = format!("{name}{suffix}");
        match rename(&old.join(&file), &new.join(&file)) {
            Ok(()) => moved.push(file),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                // A database must not be left apart from its -wal.
                for file in moved {
                    rename(&new.join(&file), &old.join(&file))?;
                }
                return copy_worklist_state_db(old, new, name);
            }
        }
    }
    Ok(())
}

// Copy everything under temporary names, then give the final ones. A run that
// stops early leaves only temporary files, which the next one writes over. The
// files in `old` stay.
fn copy_worklist_state_db(old: &Path, new: &Path, name: &str) -> std::io::Result<()> {
    let partial = |file: &str| new.join(format!("{file}.partial"));
    let mut copied = Vec::new();
    for suffix in DB_FILE_SUFFIXES {
        let file = format!("{name}{suffix}");
        if old.join(&file).exists() {
            std::fs::copy(old.join(&file), partial(&file))?;
            copied.push(file);
        }
    }
    for file in copied {
        std::fs::rename(partial(&file), new.join(&file))?;
    }
    Ok(())
}

#[cfg(test)]
mod move_worklist_state_db_tests {
    use super::{move_worklist_state_db, worklist_state_db_for_run};
    use std::path::{Path, PathBuf};

    fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::rename(from, to)
    }

    fn other_disk(_: &Path, _: &Path) -> std::io::Result<()> {
        Err(std::io::Error::other("cross-device link"))
    }

    fn groups(path: &Path) -> i64 {
        rusqlite::Connection::open(path)
            .and_then(|c| c.query_row("SELECT count(*) FROM g", [], |r| r.get(0)))
            .unwrap()
    }

    // Two folders, with two groups still in the old database's -wal file, as
    // after a Bram that crashed.
    fn crashed_db() -> (PathBuf, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("bram-state-copy-{}", uuid::Uuid::new_v4()));
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let live = rusqlite::Connection::open(old.join("p.db")).unwrap();
        live.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE g (x); INSERT INTO g VALUES (1), (2);",
        )
        .unwrap();
        for suffix in ["", "-wal"] {
            std::fs::copy(
                old.join(format!("p.db{suffix}")),
                old.join(format!("q.db{suffix}")),
            )
            .unwrap();
        }
        drop(live);
        (root, old, new)
    }

    #[test]
    fn a_failed_rename_copies_and_redoes_a_partial_copy() {
        let (root, old, new) = crashed_db();
        // What an interrupted run left behind.
        std::fs::write(new.join("q.db.partial"), "half").unwrap();
        std::fs::write(new.join("q.db-shm.partial"), "half").unwrap();
        let (path, error) = worklist_state_db_for_run(&old, &new, "q.db", other_disk);
        assert!(error.is_none());
        assert_eq!(path, new.join("q.db"));
        assert!(old.join("q.db").exists() && old.join("q.db-wal").exists());
        assert_eq!(groups(&path), 2);
        // Newer groups in the new place are not copied over.
        rusqlite::Connection::open(&path)
            .unwrap()
            .execute("INSERT INTO g VALUES (3)", [])
            .unwrap();
        move_worklist_state_db(&old, &new, "q.db", other_disk).unwrap();
        assert_eq!(groups(&path), 3);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_copy_keeps_the_old_database_for_the_run() {
        let (root, old, new) = crashed_db();
        // A folder where the database's copy goes: the copy fails for real.
        std::fs::create_dir(new.join("q.db.partial")).unwrap();
        let (path, error) = worklist_state_db_for_run(&old, &new, "q.db", other_disk);
        assert!(error.is_some());
        assert_eq!(path, old.join("q.db"));
        assert!(!new.join("q.db").exists() && !new.join("q.db-wal").exists());
        // The same answer for the rest of the run, even once a move would work.
        std::fs::remove_dir(new.join("q.db.partial")).unwrap();
        let (again, _) = worklist_state_db_for_run(&old, &new, "q.db", rename);
        assert_eq!(again, old.join("q.db"));
        assert!(!new.join("q.db").exists());
        // The next launch tries again.
        move_worklist_state_db(&old, &new, "q.db", rename).unwrap();
        assert_eq!(groups(&new.join("q.db")), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_side_file_already_renamed_goes_back() {
        let (root, old, new) = crashed_db();
        std::fs::create_dir(new.join("q.db.partial")).unwrap();
        // The -wal renames, the database does not.
        let result = move_worklist_state_db(&old, &new, "q.db", |from, to| {
            if from.ends_with("q.db") {
                other_disk(from, to)
            } else {
                rename(from, to)
            }
        });
        assert!(result.is_err());
        assert!(old.join("q.db-wal").exists() && !new.join("q.db-wal").exists());
        assert_eq!(groups(&old.join("q.db")), 2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_database_moves_once_and_never_over_another() {
        let root = std::env::temp_dir().join(format!("bram-state-move-{}", uuid::Uuid::new_v4()));
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        let live = rusqlite::Connection::open(old.join("p.db")).unwrap();
        live.execute_batch(
            "PRAGMA journal_mode=WAL; CREATE TABLE g (x); INSERT INTO g VALUES (1), (2);",
        )
        .unwrap();
        // The rows are still in the -wal file, as after a Bram that crashed.
        for suffix in ["", "-wal"] {
            std::fs::copy(
                old.join(format!("p.db{suffix}")),
                old.join(format!("q.db{suffix}")),
            )
            .unwrap();
        }
        drop(live);
        move_worklist_state_db(&old, &new, "q.db", rename).unwrap();
        assert!(!old.join("q.db").exists() && !old.join("q.db-wal").exists());
        assert_eq!(groups(&new.join("q.db")), 2);
        // An older Bram made another one in the old place: it stays there.
        std::fs::write(old.join("q.db"), "older").unwrap();
        move_worklist_state_db(&old, &new, "q.db", rename).unwrap();
        assert_eq!(groups(&new.join("q.db")), 2);
        assert!(old.join("q.db").exists());
        // Nothing to move, and one folder for both, as on Windows.
        move_worklist_state_db(&old, &new, "none.db", rename).unwrap();
        move_worklist_state_db(&new, &new, "q.db", rename).unwrap();
        assert_eq!(groups(&new.join("q.db")), 2);
        let _ = std::fs::remove_dir_all(&root);
    }
}

// True on the FIRST successful open of the mirror db this process (used to
// gate the one-time `op=open` trace line the item's prompt asks for).
static WORKLIST_STATE_DB_OPENED_ONCE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

// Open the state-mirror db for `app`, tracing `op=open` on the first
// successful open this process and `op=error stage=open` on any failure.
// Returns None on any failure — every caller treats that as "mirror
// unavailable, skip" and never blocks the file-write path.
pub(crate) fn worklist_state_open<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> Option<rusqlite::Connection> {
    let path = worklist_state_db_path(app)?;
    let existed = path.exists();
    match worklist_state::open(&path.to_string_lossy()) {
        Ok(conn) => {
            if bram_trace_enabled()
                && !WORKLIST_STATE_DB_OPENED_ONCE.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                append_bram_trace_line(
                    app,
                    "state-mirror",
                    &format!(
                        "op=open path={} state={}",
                        path.display(),
                        if existed { "existing" } else { "created" }
                    ),
                );
            }
            Some(conn)
        }
        Err(e) => {
            if bram_trace_enabled() {
                append_bram_trace_line(
                    app,
                    "state-mirror",
                    &format!("op=error stage=open detail={}", e),
                );
            }
            None
        }
    }
}

//! The Git tab's commit, init and file list.

use super::{
    append_bram_trace_line, commit_message_closing_keyword, emit_replayable_signal, git_base_rev,
    git_in, git_index_tree, git_reset_index_paths, git_toplevel_of, guard_policy, hidden_command,
    index_lock_gave_up, json_reply, project_root, retry_on_index_lock, staged_path_covered_by,
    unsettled_conflict, unsettled_conflict_advice, INDEX_LOCK_RETRY_MAX_WAIT_MS,
    INDEX_LOCK_RETRY_STEP_MS,
};
use std::path::Path;
use tauri::AppHandle;

// git-tab-freestyle: the Git tab's two host routes. Working-tree state for
// the pane, and a user-click commit of exactly the ticked paths, so the user's
// own staged work is never swept in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
enum WorktreeState {
    Untracked,
    Modified,
    Deleted,
    Staged,
    StagedModified,
    Renamed,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorktreeEntry {
    path: String,
    state: WorktreeState,
    staged: bool,
    /// The old name of a rename. The pane prints it in the commit dialog's
    /// commands but sends only `path`, so the commit looks it up here to
    /// record its removal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    renamed_from: Option<String>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorktreeStatus {
    branch: String,
    entries: Vec<WorktreeEntry>,
    raw: String,
    /// What `git ls-files` lists: the paths now tracked (Jon, 2026-11-23:
    /// "a git ls-files option to see what is now tracked").
    tracked: Vec<String>,
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct GitTabCommitRequest {
    #[serde(default)]
    paths: Vec<String>,
    #[serde(default)]
    message: String,
}

fn parse_worktree_entry(xy: &str, path: &str) -> WorktreeEntry {
    let mut it = xy.chars();
    let x = it.next().unwrap_or(' ');
    let y = it.next().unwrap_or(' ');
    let (state, staged) = match (x, y) {
        ('?', '?') => (WorktreeState::Untracked, false),
        ('R', _) | ('C', _) if y == ' ' => (WorktreeState::Renamed, true),
        ('D', ' ') => (WorktreeState::Deleted, true),
        (' ', 'D') => (WorktreeState::Deleted, false),
        (' ', _) => (WorktreeState::Modified, false),
        (_, ' ') => (WorktreeState::Staged, true),
        (_, _) => (WorktreeState::StagedModified, true),
    };
    WorktreeEntry {
        path: path.replace('\\', "/"),
        state,
        staged,
        renamed_from: None,
    }
}

// `git status --porcelain=v1 -z`: "XY path\0"; a rename or copy carries the
// old name as a second NUL-terminated field.
fn parse_worktree_porcelain(raw: &str) -> Vec<WorktreeEntry> {
    let mut out = Vec::new();
    let mut fields = raw.split('\0').filter(|f| !f.is_empty());
    while let Some(f) = fields.next() {
        if f.len() < 4 {
            continue;
        }
        let (xy, path) = (&f[..2], &f[3..]);
        let mut entry = parse_worktree_entry(xy, path);
        // Either column can say so: ` R` is a rename staged with `add -N`.
        if xy.contains('R') || xy.contains('C') {
            let old = fields.next().map(|p| p.replace('\\', "/"));
            if xy.contains('R') {
                entry.renamed_from = old;
            }
        }
        out.push(entry);
    }
    out
}

fn git_worktree_entries(root: &Path) -> Result<Vec<WorktreeEntry>, String> {
    git_in(
        root,
        None,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    )
    .map(|raw| parse_worktree_porcelain(&raw))
}

fn git_worktree_status(root: &Path) -> Result<WorktreeStatus, String> {
    let entries = git_worktree_entries(root)?;
    let raw = git_in(root, None, &["status"]).unwrap_or_default();
    let branch = git_in(root, None, &["symbolic-ref", "--short", "-q", "HEAD"])
        .or_else(|_| git_in(root, None, &["rev-parse", "--short", "HEAD"]))
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let tracked: Vec<String> = git_in(root, None, &["ls-files", "-z"])
        .unwrap_or_default()
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(|s| s.replace('\\', "/"))
        .collect();
    Ok(WorktreeStatus {
        branch,
        entries,
        raw,
        tracked,
    })
}

// A path from the pane: relative, inside the repo, no `..`. Judged by
// spelling so Windows absolutes are refused on every platform.
fn git_tab_clean_path(p: &str) -> Result<String, String> {
    let folded = p.trim().replace('\\', "/");
    let b = folded.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    if folded.is_empty()
        || folded.starts_with('/')
        || drive
        || Path::new(&folded).is_absolute()
        || folded.split('/').any(|s| s == ".." || s == ".")
    {
        return Err(format!("path outside the repository: {}", p));
    }
    Ok(folded)
}

// Why the chosen paths can't be committed on their own right now. git refuses
// the same cases: the commit has one parent, so it would drop a merge, and it
// takes files as they are on disk, conflict markers included.
fn git_tab_commit_refusal(root: &Path, paths: &[String]) -> Option<String> {
    for (head, what, cancel) in [
        ("MERGE_HEAD", "merge", "git merge --abort"),
        (
            "CHERRY_PICK_HEAD",
            "cherry-pick or rebase",
            "git status shows how",
        ),
    ] {
        if git_in(root, None, &["rev-parse", "-q", "--verify", head]).is_ok() {
            return Some(format!(
                "a {} is in progress, so files can't be committed one by one. Finish it or \
                 cancel it in the terminal ({}), then commit here.",
                what, cancel
            ));
        }
    }
    let file = unsettled_conflict(root, paths)?;
    Some(format!(
        "{}, then commit here.",
        unsettled_conflict_advice(&file)
    ))
}

// Run `git commit` for the Git tab. The project's hooks run, and git signs if
// the project asks for it. The process gets no terminal: a passphrase prompt
// on the one Bram was started from would wait there unseen, and without one it
// fails with a message. A signing tool with its own window still works.
fn git_tab_run_commit(root: &Path, index: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = hidden_command("git");
    cmd.current_dir(root).args(args).env_remove("GPG_TTY");
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: setsid is async-signal-safe and touches no memory.
        unsafe {
            cmd.pre_exec(|| {
                libc::setsid();
                Ok(())
            });
        }
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(String::new());
    }
    // Git sends a hook's output to stderr; its own refusals can be on stdout.
    let said = [&out.stderr, &out.stdout]
        .map(|b| String::from_utf8_lossy(b).trim().to_string())
        .into_iter()
        .find(|text| !text.is_empty());
    Err(said.unwrap_or_else(|| {
        "git commit refused and didn't say why. A hook in this project may have stopped it."
            .to_string()
    }))
}

// Whether a renamed file's old name only reaches one of the chosen files: the
// names differ in capitals and this disk ignores that.
fn only_capitals_differ(root: &Path, old: &str, chosen: &[String]) -> bool {
    chosen.iter().any(|new| {
        new.to_lowercase() == old.to_lowercase()
            && same_file::is_same_file(root.join(old), root.join(new)).unwrap_or(false)
    })
}

// Commit what is staged except `others`, from a copy of the index in which
// those are as in `base`. For when the paths can't be named to `git commit`:
// on a disk that ignores capitals it fails on the two names of one file.
fn git_tab_commit_without(
    root: &Path,
    base: &str,
    others: &[&str],
    args: &[&str],
) -> Result<String, String> {
    let index = git_in(root, None, &["rev-parse", "--git-path", "index"])?;
    let index = root.join(index.trim_end_matches(['\r', '\n']));
    let mut name = index.clone().into_os_string();
    name.push(format!(".bram-tab-{}", std::process::id()));
    let copy = std::path::PathBuf::from(name);
    std::fs::copy(&index, &copy).map_err(|e| e.to_string())?;
    let others: Vec<String> = others.iter().map(|p| format!(":(literal){}", p)).collect();
    let mut reset = vec!["reset", "-q", base, "--"];
    reset.extend(others.iter().map(|p| p.as_str()));
    let result =
        git_in(root, Some(&copy), &reset).and_then(|_| git_tab_run_commit(root, Some(&copy), args));
    let _ = std::fs::remove_file(&copy);
    result
}

// Commit exactly `paths` (working-tree content), with the commands the dialog
// shows: `git add`, then `git commit -- <paths>`. Other staged work stays
// staged and out of the commit. If git or a hook refuses, the paths go back to
// how they were staged before.
fn git_tab_commit(
    root: &Path,
    paths: &[String],
    message: &str,
) -> Result<(String, String), String> {
    let chosen: Vec<String> = paths
        .iter()
        .map(|p| git_tab_clean_path(p))
        .collect::<Result<_, _>>()?;
    let entries: Vec<WorktreeEntry> = git_worktree_entries(root)?
        .into_iter()
        .filter(|e| chosen.contains(&e.path))
        .collect();
    let renamed_from: Vec<String> = entries
        .iter()
        .filter_map(|e| e.renamed_from.clone())
        .filter(|old| !chosen.contains(old))
        .collect();
    // `git add` finds nothing at a path whose deletion is already staged.
    let added: Vec<&str> = chosen
        .iter()
        .filter(|p| {
            !entries
                .iter()
                .any(|e| e.path == **p && e.staged && e.state == WorktreeState::Deleted)
        })
        .map(|p| p.as_str())
        .collect();
    let locked = |run: &dyn Fn() -> Result<String, String>| {
        retry_on_index_lock(
            run,
            std::time::Duration::from_millis(INDEX_LOCK_RETRY_STEP_MS),
            std::time::Duration::from_millis(INDEX_LOCK_RETRY_MAX_WAIT_MS),
            |_| {},
        )
        .map_err(|e| {
            if index_lock_gave_up(&e) {
                "another git command is running in this folder, so nothing was committed. \
                 Click Commit again in a moment; if this repeats, ask the agent to look \
                 at .git/index.lock."
                    .to_string()
            } else {
                e
            }
        })
    };
    let index_before = git_index_tree(root);
    let result = (|| -> Result<(), String> {
        if !added.is_empty() {
            let mut add = vec!["--literal-pathspecs", "add", "--"];
            add.extend(&added);
            locked(&|| git_in(root, None, &add))?;
        }
        let base = git_base_rev(root);
        let staged = git_in(
            root,
            None,
            &[
                "diff",
                "--cached",
                "--name-only",
                "--no-renames",
                "-z",
                &base,
            ],
        )?;
        let (ours, others): (Vec<&str>, Vec<&str>) =
            staged.split('\0').filter(|f| !f.is_empty()).partition(|f| {
                chosen
                    .iter()
                    .chain(&renamed_from)
                    .any(|p| staged_path_covered_by(p, f))
            });
        if ours.is_empty() {
            return Err("nothing to commit: the chosen files match the last commit".to_string());
        }
        let mut commit = vec!["--literal-pathspecs", "commit", "-m", message.trim_end()];
        let (aliases, reused): (Vec<&String>, Vec<&String>) = renamed_from
            .iter()
            .filter(|old| std::fs::symlink_metadata(root.join(old)).is_ok())
            .partition(|old| only_capitals_differ(root, old, &chosen));
        match reused.first() {
            // Something else now has a renamed file's old name, and git would
            // commit that too if the name were given. With nothing else
            // staged, what is staged is the commit.
            Some(_) if others.is_empty() => {}
            Some(old) => {
                return Err(format!(
                    "{old} was renamed, and something new has its old name, so this commit can't \
                     leave out the other staged files. Commit or unstage those first."
                ))
            }
            None if !aliases.is_empty() => {
                if !others.is_empty() {
                    return locked(&|| git_tab_commit_without(root, &base, &others, &commit))
                        .map(|_| ());
                }
            }
            None => {
                commit.push("--");
                commit.extend(chosen.iter().chain(&renamed_from).map(|p| p.as_str()));
            }
        }
        locked(&|| git_tab_run_commit(root, None, &commit)).map(|_| ())
    })();
    if let Err(e) = result {
        // No tree while another file has a conflict: then take back only the
        // new files.
        let (rev, back) = match index_before {
            Some(tree) => (tree, chosen),
            None => (
                git_base_rev(root),
                entries
                    .into_iter()
                    .filter(|e| e.state == WorktreeState::Untracked)
                    .map(|e| e.path)
                    .collect(),
            ),
        };
        let back: Vec<String> = back.iter().map(|p| format!(":(literal){}", p)).collect();
        if !back.is_empty() {
            let _ = git_reset_index_paths(root, &rev, &back);
        }
        return Err(e);
    }
    let made = git_in(root, None, &["log", "-1", "--format=%H%n%s"])?;
    let (sha, subject) = made
        .trim_end()
        .split_once('\n')
        .unwrap_or((made.trim(), ""));
    Ok((sha.to_string(), subject.to_string()))
}

// Whether a repository is here or in a parent folder, readable or not: git
// answers "not a repository" and "not yours to read" with the same exit code.
fn has_git_dir(root: &Path) -> bool {
    root.ancestors().any(|d| d.join(".git").exists())
}

fn git_tab_init(root: &Path) -> Result<String, String> {
    if git_toplevel_of(root).is_some() {
        return Err("already a git repository".to_string());
    }
    if has_git_dir(root) {
        return Err("this folder has a repository that git can't read".to_string());
    }
    git_in(root, None, &["init", "-q"])?;
    let branch = git_in(root, None, &["symbolic-ref", "--short", "-q", "HEAD"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    Ok(branch)
}

pub(crate) fn handle_git_init<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> (u16, &'static str, Vec<u8>) {
    const TEXT: &str = "text/plain; charset=utf-8";
    let Some(root) = project_root(Some(app)) else {
        return (500, TEXT, b"no project root".to_vec());
    };
    match git_tab_init(&root) {
        Ok(branch) => {
            emit_replayable_signal(app, "git-status-changed");
            emit_replayable_signal(app, "enhance-status-changed");
            append_bram_trace_line(
                app,
                "git-init",
                &format!("op=init branch={} source=git-tab", branch),
            );
            json_reply(200, serde_json::json!({ "ok": true, "branch": branch }))
        }
        Err(e) if e == "already a git repository" => (409, TEXT, e.into_bytes()),
        Err(e) => (500, TEXT, e.into_bytes()),
    }
}

pub(crate) fn handle_git_worktree<R: tauri::Runtime>(
    app: &AppHandle<R>,
) -> (u16, &'static str, Vec<u8>) {
    const JSON: &str = "application/json; charset=utf-8";
    let t0 = std::time::Instant::now();
    let Some(root) = project_root(Some(app)) else {
        return (
            200,
            JSON,
            serde_json::json!({ "error": "not-a-git-repo" })
                .to_string()
                .into_bytes(),
        );
    };
    match git_worktree_status(&root) {
        Ok(status) => {
            append_bram_trace_line(
                app,
                "git-worktree",
                &format!(
                    "op=read entries={} ms={}",
                    status.entries.len(),
                    t0.elapsed().as_millis()
                ),
            );
            (200, JSON, serde_json::to_vec(&status).unwrap_or_default())
        }
        Err(e) => {
            let error = if has_git_dir(&root) {
                "git-failed"
            } else {
                "not-a-git-repo"
            };
            json_reply(200, serde_json::json!({ "error": error, "detail": e }))
        }
    }
}

// For the trace. Cut by characters: git's output is not ours to trust, and a
// panic here would fail a request whose commit already happened.
fn short_sha(sha: &str) -> &str {
    sha.char_indices()
        .nth(7)
        .map_or(sha, |(end, _)| &sha[..end])
}

pub(crate) fn handle_git_commit<R: tauri::Runtime>(
    app: &AppHandle<R>,
    body: &[u8],
) -> (u16, &'static str, Vec<u8>) {
    const TEXT: &str = "text/plain; charset=utf-8";
    let bad = |m: &str| (400, TEXT, m.as_bytes().to_vec());
    let req: GitTabCommitRequest = match serde_json::from_slice(body) {
        Ok(r) => r,
        Err(e) => return bad(&format!("invalid JSON body: {}", e)),
    };
    if req.paths.is_empty() {
        return bad("no paths to commit");
    }
    if req.message.trim().is_empty() {
        return bad("commit message is empty");
    }
    if let Some(phrase) = commit_message_closing_keyword(&req.message) {
        return bad(&format!(
            "commit message contains the forge closing keyword \"{}\" — the forge would auto-close that issue at push, bypassing the close-on-commit dialog. Rephrase as \"Refs #N\" (closing is decided in the dialog) and retry.",
            phrase
        ));
    }
    if guard_policy::contains_session_url(&req.message) {
        return bad(
            "commit message contains an agent session URL or Claude-Session trailer — session links are private telemetry and must not enter repository history. Remove the trailer/URL and retry.",
        );
    }
    let Some(root) = project_root(Some(app)) else {
        return (500, TEXT, b"no project root".to_vec());
    };
    if let Some(why) = git_tab_commit_refusal(&root, &req.paths) {
        return (409, TEXT, why.into_bytes());
    }
    match git_tab_commit(&root, &req.paths, &req.message) {
        Ok((sha, subject)) => {
            emit_replayable_signal(app, "git-status-changed");
            append_bram_trace_line(
                app,
                "git-commit",
                &format!(
                    "op=committed sha={} paths={} source=git-tab",
                    short_sha(&sha),
                    req.paths.len()
                ),
            );
            json_reply(
                200,
                serde_json::json!({ "ok": true, "sha": sha, "subject": subject }),
            )
        }
        Err(e) if e.starts_with("nothing to commit") || e.starts_with("path outside") => bad(&e),
        Err(e) => {
            eprintln!("[http /__git/commit] {}", e);
            (500, TEXT, e.into_bytes())
        }
    }
}

#[cfg(test)]
mod git_tab_tests {
    use super::*;
    use crate::git_tab_tests::{g, temp_repo};

    #[test]
    fn worktree_status_maps_states() {
        let dir = temp_repo("status");
        std::fs::write(dir.join("base.txt"), "changed\n").unwrap();
        std::fs::write(dir.join("new.txt"), "n\n").unwrap();
        std::fs::write(dir.join("staged.txt"), "s\n").unwrap();
        g(&dir, &["add", "staged.txt"]);
        let st = git_worktree_status(&dir).unwrap();
        let find = |p: &str| st.entries.iter().find(|e| e.path == p).cloned().unwrap();
        assert_eq!(find("new.txt").state, WorktreeState::Untracked);
        assert!(!find("new.txt").staged);
        assert_eq!(find("base.txt").state, WorktreeState::Modified);
        assert!(!find("base.txt").staged);
        assert_eq!(find("staged.txt").state, WorktreeState::Staged);
        assert!(find("staged.txt").staged);
        assert!(!st.branch.is_empty());
        assert!(st.raw.contains("new.txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_takes_only_given_paths() {
        let dir = temp_repo("commit");
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        std::fs::write(dir.join("other.txt"), "o\n").unwrap();
        std::fs::write(dir.join("pre.txt"), "p\n").unwrap();
        g(&dir, &["add", "pre.txt"]);
        let (sha, subject) = git_tab_commit(&dir, &["a.txt".to_string()], "Add a\n\nbody").unwrap();
        assert_eq!(subject, "Add a");
        assert_eq!(g(&dir, &["rev-parse", "HEAD"]).trim(), sha);
        let tree = g(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(tree.contains("a.txt") && tree.contains("base.txt"));
        assert!(!tree.contains("other.txt") && !tree.contains("pre.txt"));
        let st = git_worktree_status(&dir).unwrap();
        let find = |p: &str| st.entries.iter().find(|e| e.path == p).cloned();
        assert_eq!(find("other.txt").unwrap().state, WorktreeState::Untracked);
        assert_eq!(find("pre.txt").unwrap().state, WorktreeState::Staged);
        assert!(find("a.txt").is_none());
        assert!(git_tab_commit(&dir, &["../x".to_string()], "m").is_err());
        assert!(git_tab_commit(&dir, &["a.txt".to_string()], "m")
            .unwrap_err()
            .starts_with("nothing to commit"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_blocked_by_index_lock_changes_nothing() {
        let dir = temp_repo("lock");
        std::fs::write(dir.join("base.txt"), "new\n").unwrap();
        let head = g(&dir, &["rev-parse", "HEAD"]);
        let lock = dir.join(".git").join("index.lock");
        std::fs::write(&lock, "").unwrap();
        let err = git_tab_commit(&dir, &["base.txt".to_string()], "m").unwrap_err();
        assert!(err.starts_with("another git command is running"), "{err}");
        std::fs::remove_file(&lock).unwrap();
        assert_eq!(g(&dir, &["rev-parse", "HEAD"]), head);
        assert_eq!(g(&dir, &["status", "--porcelain"]), " M base.txt\n");
        // A lock that clears in time is waited out, and nothing stays staged.
        std::fs::write(&lock, "").unwrap();
        let release = lock.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::fs::remove_file(release).unwrap();
        });
        git_tab_commit(&dir, &["base.txt".to_string()], "m").unwrap();
        t.join().unwrap();
        assert_eq!(g(&dir, &["status", "--porcelain"]), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_of_a_rename_removes_the_old_name() {
        let dir = temp_repo("rename");
        std::fs::write(dir.join("base.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        g(&dir, &["commit", "-qam", "longer"]);
        g(&dir, &["mv", "base.txt", "new.txt"]);
        // A new file under the old name stays out of the commit.
        std::fs::write(dir.join("base.txt"), "something else\n").unwrap();
        let entries = git_worktree_status(&dir).unwrap().entries;
        assert_eq!(entries[0].path, "new.txt");
        assert_eq!(entries[0].state, WorktreeState::Renamed);
        // The pane is sent the old name, and no such field for other files.
        let sent = serde_json::to_value(&entries).unwrap();
        assert_eq!(sent[0]["renamedFrom"], "base.txt");
        assert!(sent[1].get("renamedFrom").is_none(), "{sent}");
        git_tab_commit(&dir, &["new.txt".to_string()], "Rename").unwrap();
        let tree = g(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert_eq!(tree, "new.txt\n");
        assert_eq!(g(&dir, &["status", "--porcelain"]), "?? base.txt\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    fn hook(dir: &Path, name: &str, body: &str) {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(".git/hooks").join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_hook_that_refuses_is_quoted_and_the_staging_goes_back() {
        let dir = temp_repo("hook");
        std::fs::write(dir.join("base.txt"), "staged part\n").unwrap();
        std::fs::write(dir.join("pre.txt"), "p\n").unwrap();
        g(&dir, &["add", "base.txt", "pre.txt"]);
        std::fs::write(dir.join("base.txt"), "staged part\nand more\n").unwrap();
        std::fs::write(dir.join("new.txt"), "n\n").unwrap();
        let state = || {
            (
                g(&dir, &["ls-files", "-s"]),
                g(&dir, &["status", "--porcelain"]),
                g(&dir, &["rev-parse", "HEAD"]),
            )
        };
        let before = state();
        let both = ["base.txt".to_string(), "new.txt".to_string()];
        hook(
            &dir,
            "pre-commit",
            "echo 'line 1'\necho 'line 2' >&2\nexit 1",
        );
        assert_eq!(
            git_tab_commit(&dir, &both, "m").unwrap_err(),
            "line 1\nline 2"
        );
        assert_eq!(state(), before);
        hook(&dir, "pre-commit", "exit 1");
        let silent = git_tab_commit(&dir, &both, "m").unwrap_err();
        assert!(silent.starts_with("git commit refused"), "{silent}");
        assert_eq!(state(), before);
        // Hooks that pass: one sees the files, one changes the message.
        hook(
            &dir,
            "pre-commit",
            "git diff --cached --name-only > .git/saw",
        );
        hook(&dir, "commit-msg", "echo 'From the hook' > \"$1\"");
        let (_, subject) = git_tab_commit(&dir, &both, "m").unwrap();
        assert_eq!(subject, "From the hook");
        let saw = std::fs::read_to_string(dir.join(".git/saw")).unwrap();
        assert_eq!(saw, "base.txt\nnew.txt\n");
        assert_eq!(g(&dir, &["status", "--porcelain"]), "A  pre.txt\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_beside_a_conflict_and_before_the_first_commit() {
        let dir = temp_repo("beside");
        std::fs::write(dir.join("base.txt"), "stashed\n").unwrap();
        g(&dir, &["stash", "-q"]);
        std::fs::write(dir.join("base.txt"), "ours\n").unwrap();
        g(&dir, &["commit", "-qam", "ours"]);
        assert!(git_in(&dir, None, &["stash", "pop"]).is_err());
        std::fs::write(dir.join("other.txt"), "o\n").unwrap();
        let other = ["other.txt".to_string()];
        // An empty message makes git refuse: the new file is untracked again.
        assert!(git_tab_commit(&dir, &other, "").is_err());
        let status = g(&dir, &["status", "--porcelain"]);
        assert_eq!(status, "UU base.txt\n?? other.txt\n");
        git_tab_commit(&dir, &other, "other").unwrap();
        assert_eq!(g(&dir, &["status", "--porcelain"]), "UU base.txt\n");
        // A repository with no commits yet.
        g(&dir, &["reset", "-q", "--hard"]);
        g(&dir, &["checkout", "-q", "--orphan", "fresh"]);
        g(&dir, &["rm", "-rfq", "--cached", "."]);
        assert!(git_tab_commit(&dir, &other, "").is_err());
        assert_eq!(g(&dir, &["ls-files"]), "");
        let (_, subject) = git_tab_commit(&dir, &other, "first").unwrap();
        assert_eq!(subject, "first");
        assert_eq!(g(&dir, &["ls-tree", "--name-only", "HEAD"]), "other.txt\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reused_old_name_and_other_staged_work_is_refused() {
        let dir = temp_repo("reused");
        g(&dir, &["mv", "base.txt", "new.txt"]);
        std::fs::write(dir.join("base.txt"), "something else\n").unwrap();
        std::fs::write(dir.join("pre.txt"), "p\n").unwrap();
        g(&dir, &["add", "pre.txt"]);
        let before = g(&dir, &["status", "--porcelain"]);
        let why = git_tab_commit(&dir, &["new.txt".to_string()], "m").unwrap_err();
        assert!(why.starts_with("base.txt was renamed"), "{why}");
        assert_eq!(g(&dir, &["status", "--porcelain"]), before);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commit_of_a_file_moved_into_a_folder_of_its_own_name() {
        let dir = temp_repo("rename-dir");
        g(&dir, &["mv", "base.txt", "tmp"]);
        std::fs::create_dir(dir.join("base.txt")).unwrap();
        g(&dir, &["mv", "tmp", "base.txt/inner"]);
        git_tab_commit(&dir, &["base.txt/inner".to_string()], "Move").unwrap();
        let tree = g(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert_eq!(tree, "base.txt/inner\n");
        assert_eq!(g(&dir, &["status", "--porcelain"]), "");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unfinished_merge_and_conflicts_are_refused() {
        let dir = temp_repo("merge");
        let base = vec!["base.txt".to_string()];
        assert_eq!(git_tab_commit_refusal(&dir, &base), None);
        // A stash that conflicts leaves unmerged files and no merge.
        std::fs::write(dir.join("base.txt"), "stashed\n").unwrap();
        g(&dir, &["stash", "-q"]);
        std::fs::write(dir.join("base.txt"), "ours\n").unwrap();
        g(&dir, &["commit", "-qam", "ours"]);
        assert!(git_in(&dir, None, &["stash", "pop"]).is_err());
        std::fs::write(dir.join("other.txt"), "o\n").unwrap();
        let why = git_tab_commit_refusal(&dir, &base).unwrap();
        assert!(why.starts_with("base.txt still has a conflict"), "{why}");
        assert_eq!(
            git_tab_commit_refusal(&dir, &["other.txt".to_string()]),
            None
        );
        g(&dir, &["reset", "-q", "--hard"]);
        // A merge blocks every file until it is finished.
        g(&dir, &["checkout", "-q", "-b", "side", "HEAD~1"]);
        std::fs::write(dir.join("base.txt"), "theirs\n").unwrap();
        g(&dir, &["commit", "-qam", "theirs"]);
        g(&dir, &["checkout", "-q", "-"]);
        assert!(git_in(&dir, None, &["merge", "side"]).is_err());
        for path in ["base.txt", "other.txt"] {
            let why = git_tab_commit_refusal(&dir, &[path.to_string()]).unwrap();
            assert!(why.starts_with("a merge is in progress"), "{why}");
        }
        std::fs::write(dir.join("base.txt"), "both\n").unwrap();
        g(&dir, &["commit", "-qam", "merged"]);
        assert_eq!(git_tab_commit_refusal(&dir, &base), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_commit_in_a_new_repository() {
        let dir = temp_repo("unborn");
        g(&dir, &["update-ref", "-d", "HEAD"]);
        g(&dir, &["rm", "-q", "--cached", "base.txt"]);
        std::fs::write(dir.join("staged.txt"), "s\n").unwrap();
        g(&dir, &["add", "staged.txt"]);
        git_tab_commit(&dir, &["base.txt".to_string()], "first").unwrap();
        assert_eq!(g(&dir, &["rev-list", "--count", "HEAD"]).trim(), "1");
        assert_eq!(g(&dir, &["status", "--porcelain"]), "A  staged.txt\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn init_creates_repo_once() {
        let dir = std::env::temp_dir().join(format!("bram-git-tab-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let branch = git_tab_init(&dir).unwrap();
        assert!(!branch.is_empty());
        assert!(dir.join(".git").exists());
        assert_eq!(git_tab_init(&dir).unwrap_err(), "already a git repository");
        // One git can't read is left as it is, not started over.
        std::fs::write(dir.join(".git").join("HEAD"), "damaged").unwrap();
        assert!(git_tab_init(&dir).unwrap_err().contains("can't read"));
        assert_eq!(
            std::fs::read_to_string(dir.join(".git").join("HEAD")).unwrap(),
            "damaged"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_sha_takes_any_text() {
        assert_eq!(short_sha("0123456789"), "0123456");
        assert_eq!(short_sha("ab"), "ab");
        assert_eq!(short_sha("Good \u{201c}é\u{201d}"), "Good \u{201c}é");
    }

    // `Readme.md` to `README.md`, and a folder whose capitals changed, with
    // another file staged: one name on a disk that ignores case.
    #[test]
    fn a_rename_that_only_changes_capitals_commits() {
        let dir = temp_repo("capitals");
        std::fs::write(dir.join("Readme.md"), "read me\n").unwrap();
        std::fs::create_dir(dir.join("Docs")).unwrap();
        std::fs::write(dir.join("Docs/a.md"), "a page\n").unwrap();
        g(&dir, &["add", "-A"]);
        g(&dir, &["commit", "-qm", "files"]);
        if !dir.join("README.md").exists() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        g(&dir, &["mv", "Readme.md", "README.md"]);
        // The folder keeps its old capitals on disk; only git's name changes.
        g(&dir, &["rm", "-q", "--cached", "Docs/a.md"]);
        std::fs::rename(dir.join("Docs"), dir.join("moving")).unwrap();
        std::fs::rename(dir.join("moving"), dir.join("docs")).unwrap();
        g(&dir, &["add", "docs/a.md"]);
        std::fs::write(dir.join("pre.txt"), "p\n").unwrap();
        g(&dir, &["add", "pre.txt"]);
        let before = g(&dir, &["status", "--porcelain"]);
        let paths = ["README.md".to_string(), "docs/a.md".to_string()];
        // A refused commit leaves the staging as it was.
        assert!(git_tab_commit(&dir, &paths, "").is_err());
        assert_eq!(g(&dir, &["status", "--porcelain"]), before);
        git_tab_commit(&dir, &paths, "Capitals").unwrap();
        assert_eq!(
            g(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]),
            "README.md\nbase.txt\ndocs/a.md\n"
        );
        assert_eq!(g(&dir, &["status", "--porcelain"]), "A  pre.txt\n");
        let left: Vec<String> = std::fs::read_dir(dir.join(".git"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("bram"))
            .collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The folder not renamed on disk: `Docs/` there, `docs/` in git.
    #[test]
    fn a_folder_whose_capitals_changed_only_in_git_commits() {
        let dir = temp_repo("capitals-dir");
        std::fs::create_dir(dir.join("Docs")).unwrap();
        std::fs::write(dir.join("Docs/a.md"), "a page\n").unwrap();
        g(&dir, &["add", "-A"]);
        g(&dir, &["commit", "-qm", "files"]);
        if !dir.join("docs").exists() {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        g(&dir, &["rm", "-q", "--cached", "Docs/a.md"]);
        g(&dir, &["update-index", "--add", "docs/a.md"]);
        std::fs::write(dir.join("pre.txt"), "p\n").unwrap();
        g(&dir, &["add", "pre.txt"]);
        git_tab_commit(&dir, &["docs/a.md".to_string()], "Capitals").unwrap();
        assert_eq!(
            g(&dir, &["ls-tree", "-r", "--name-only", "HEAD"]),
            "base.txt\ndocs/a.md\n"
        );
        assert_eq!(g(&dir, &["status", "--porcelain"]), "A  pre.txt\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wire_shape_pinned() {
        let e = WorktreeEntry {
            path: "a.py".into(),
            state: WorktreeState::StagedModified,
            staged: true,
            renamed_from: None,
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"path":"a.py","state":"staged-modified","staged":true}"#
        );
    }
}

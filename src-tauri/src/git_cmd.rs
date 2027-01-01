//! The shared functions that run git.

use super::{git_commit_patch_id, hidden_command, project_root, search_index};
use std::path::Path;
use tauri::AppHandle;

// git-time-on-the-route-line: how much of a route's duration was spent in
// git. Each git_run on the request thread adds to these counters; the route
// exit line reports them (git_calls=, git_ms=) and resets them. Added
// 2026-11-20 because the record had no git timings when #475's route got
// three times cheaper at a relaunch and nothing could say why.
thread_local! {
    static GIT_ACCT: std::cell::Cell<(u32, u128)> = std::cell::Cell::new((0u32, 0u128));
}
fn git_acct_add(ms: u128) {
    GIT_ACCT.with(|c| {
        let (n, t) = c.get();
        c.set((n + 1, t + ms));
    });
}
pub(crate) fn git_acct_take() -> (u32, u128) {
    GIT_ACCT.with(|c| c.replace((0, 0)))
}

pub(crate) fn git_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    args: &[&str],
) -> Result<String, String> {
    let root = project_root(Some(app)).ok_or_else(|| "no project root".to_string())?;
    let t0 = std::time::Instant::now();
    let out = hidden_command("git").current_dir(&root).args(args).output();
    git_acct_add(t0.elapsed().as_millis());
    let out = out.map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// issue-317: `git diff --no-index` exits 1 when it finds differences, which
// `git_run` reports as failure and discards stdout — so that call used to
// bypass `git_run` with a raw Command, making those spawns invisible to
// anything instrumented here. This variant keeps the routing and tolerates a
// non-zero exit, returning stdout regardless.
pub(crate) fn git_run_allow_exit<R: tauri::Runtime>(
    app: &AppHandle<R>,
    args: &[&str],
) -> Option<String> {
    let root = project_root(Some(app))?;
    let t0 = std::time::Instant::now();
    let out = hidden_command("git").current_dir(&root).args(args).output();
    git_acct_add(t0.elapsed().as_millis());
    let out = out.ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Fetch one batch of commit patches with bounded memory (issue #250):
/// spawn `git show` and run its stdout through search_index::PatchStream,
/// which sanitizes each record's patch WHILE reading (long lines elide,
/// retention caps at PATCH_MAX_TOTAL during capture). Raw patch output is
/// never accumulated — the v0.3.14 cold rebuild that materialized every raw
/// patch (one was 41.8 MB) reached ~6 GB RSS; this path retains at most the
/// sanitized cap + one line buffer per commit. Returns the batch's
/// (sha, (sanitized, elided_lines, dropped_bytes)) records.
pub(crate) fn git_show_patch_stream(
    root: &Path,
    shas: &[&str],
) -> Result<Vec<(String, (String, usize, usize))>, String> {
    use std::io::Read;
    let mut cmd = hidden_command("git");
    cmd.current_dir(root)
        .args(["show", "--format=%x1e%H%x1f", "--patch", "--no-color", "-M"])
        .args(shas)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let mut stdout = child.stdout.take().ok_or("no stdout")?;
    let mut stream = search_index::PatchStream::new();
    let mut records = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => records.extend(stream.feed(&buf[..n])),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    }
    records.extend(stream.finish());
    let status = child.wait().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("git show exited with {}", status));
    }
    Ok(records)
}

pub(crate) fn git_output_in_dir(root: &std::path::Path, args: &[&str]) -> Option<Vec<u8>> {
    let t0 = std::time::Instant::now();
    let out = hidden_command("git").current_dir(root).args(args).output();
    git_acct_add(t0.elapsed().as_millis());
    let out = out.ok()?;
    if !out.status.success() {
        return None;
    }
    Some(out.stdout)
}

pub(crate) fn git_stdout_in_dir(root: &std::path::Path, args: &[&str]) -> Option<String> {
    let stdout = git_output_in_dir(root, args)?;
    Some(String::from_utf8_lossy(&stdout).into_owned())
}

// Find the commit in recent origin/<branch> history whose patch-id matches.
// Bounded scan; patch-ids computed lazily, first match wins (git log is
// newest-first, and a rebased twin is expected near the tip).
pub(crate) fn find_origin_commit_by_patch_id(
    root: &Path,
    branch: &str,
    patch_id: &str,
    limit: usize,
) -> Option<String> {
    let range = format!("origin/{}", branch);
    let out = hidden_command("git")
        .current_dir(root)
        .args(["log", &range, &format!("-n{}", limit), "--format=%H"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    for sha in stdout.lines() {
        let sha = sha.trim();
        if sha.is_empty() {
            continue;
        }
        if git_commit_patch_id(root, sha).as_deref() == Some(patch_id) {
            return Some(sha.to_string());
        }
    }
    None
}

pub(crate) fn git_in(root: &Path, index: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = hidden_command("git");
    cmd.current_dir(root).args(args);
    if let Some(i) = index {
        cmd.env("GIT_INDEX_FILE", i);
    }
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub(crate) fn gate_git(
    root: &std::path::Path,
    args: &[impl AsRef<std::ffi::OsStr>],
) -> Result<String, String> {
    let out = hidden_command("git")
        .current_dir(root)
        .args(args)
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod patch_id_tests {
    use super::find_origin_commit_by_patch_id;
    use crate::git_commit_patch_id;

    // Patch-id is deterministic and re-anchoring finds a commit by it in
    // origin history. Uses this repo's own origin/main; skips silently when
    // the environment lacks that ref (fresh clone without fetch, CI sandbox).
    #[test]
    fn patch_id_reanchors_to_origin_commit() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let head = std::process::Command::new("git")
            .current_dir(&root)
            .args(["rev-parse", "origin/main"])
            .output();
        let Ok(out) = head else { return };
        if !out.status.success() {
            return;
        }
        let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let Some(pid) = git_commit_patch_id(&root, &sha) else {
            // Content-less commit at origin tip (merge/empty): nothing to pin.
            return;
        };
        // Deterministic across invocations…
        assert_eq!(
            git_commit_patch_id(&root, &sha).as_deref(),
            Some(pid.as_str())
        );
        // …and the origin scan re-anchors that patch-id to the same commit.
        assert_eq!(
            find_origin_commit_by_patch_id(&root, "main", &pid, 50).as_deref(),
            Some(sha.as_str())
        );
    }
}

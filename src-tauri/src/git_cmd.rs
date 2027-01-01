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

// Every git command whose output Bram reads starts here. With the user's
// `log.showSignature` on, `log` and `show` print the signature check before the
// commit id. Only for those two: `-c` reaches hooks, which `commit` runs.
fn git_command<S: AsRef<std::ffi::OsStr>>(args: &[S]) -> std::process::Command {
    let mut cmd = hidden_command("git");
    if args
        .iter()
        .any(|a| a.as_ref() == "log" || a.as_ref() == "show")
    {
        cmd.args(["-c", "log.showSignature=false"]);
    }
    cmd.args(args);
    cmd
}

pub(crate) fn git_run<R: tauri::Runtime>(
    app: &AppHandle<R>,
    args: &[&str],
) -> Result<String, String> {
    let root = project_root(Some(app)).ok_or_else(|| "no project root".to_string())?;
    let t0 = std::time::Instant::now();
    let out = git_command(args).current_dir(&root).output();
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
    let out = git_command(args).current_dir(&root).output();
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
    let mut cmd = git_command(&["show", "--format=%x1e%H%x1f", "--patch", "--no-color", "-M"]);
    cmd.current_dir(root)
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
    let out = git_command(args).current_dir(root).output();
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
    let out = git_command(&["log", &range, &format!("-n{}", limit), "--format=%H"])
        .current_dir(root)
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
    let mut cmd = git_command(args);
    cmd.current_dir(root);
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
    let out = git_command(args)
        .current_dir(root)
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

#[cfg(test)]
mod signature_tests {
    use super::{find_origin_commit_by_patch_id, gate_git, git_in, git_show_patch_stream};
    use super::{git_output_in_dir, git_stdout_in_dir};
    use crate::git_commit_patch_id;
    use crate::git_tab_tests::{g, temp_repo};

    // With `log.showSignature` on, git prints the signature check before what
    // was asked for.
    #[test]
    fn reads_are_not_preceded_by_the_signature_check() {
        let dir = temp_repo("signed");
        let key = dir.join(".git/test-key");
        let made = std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let key = key.to_string_lossy().replace('\\', "/");
        let public = std::fs::read_to_string(format!("{key}.pub")).unwrap();
        let allowed = format!("{key}.allowed");
        std::fs::write(&allowed, format!("t@example.com {public}")).unwrap();
        g(&dir, &["config", "gpg.format", "ssh"]);
        g(&dir, &["config", "user.signingkey", &key]);
        g(&dir, &["config", "gpg.ssh.allowedSignersFile", &allowed]);
        g(&dir, &["config", "commit.gpgsign", "true"]);
        g(&dir, &["config", "log.showSignature", "true"]);
        std::fs::write(dir.join("base.txt"), "signed\n").unwrap();
        g(&dir, &["commit", "-qam", "signed change"]);
        g(&dir, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        let sha = g(&dir, &["rev-parse", "HEAD"]).trim().to_string();
        let want = format!("{sha}\nsigned change\n");
        for args in [
            &["log", "-1", "--format=%H%n%s"][..],
            &["show", "--no-patch", "--format=%H%n%s"][..],
            &["-C", ".", "log", "-1", "--format=%H%n%s"][..],
        ] {
            assert_eq!(git_in(&dir, None, args).unwrap(), want, "{args:?}");
            assert_eq!(gate_git(&dir, args).unwrap(), want, "{args:?}");
            assert_eq!(git_stdout_in_dir(&dir, args).unwrap(), want, "{args:?}");
            assert_eq!(git_output_in_dir(&dir, args).unwrap(), want.as_bytes());
        }
        let records = git_show_patch_stream(&dir, &[&sha]).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, sha);
        let patch_id = git_commit_patch_id(&dir, &sha).unwrap();
        assert_eq!(
            find_origin_commit_by_patch_id(&dir, "main", &patch_id, 1),
            Some(sha)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

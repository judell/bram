use std::path::Path;

// Mirror every file under `src` into `dst`, and rerun this script when one
// changes or a new one appears. A missing source fails the build rather than
// leave a stale installed copy behind.
fn mirror_dir(src: &Path, dst: &Path) {
    let rd = std::fs::read_dir(src)
        .unwrap_or_else(|e| panic!("failed to read {}: {}", src.display(), e));
    println!("cargo:rerun-if-changed={}", src.display());
    std::fs::create_dir_all(dst)
        .unwrap_or_else(|e| panic!("failed to create {}: {}", dst.display(), e));
    for e in rd.flatten() {
        let (from, to) = (e.path(), dst.join(e.file_name()));
        if from.is_dir() {
            mirror_dir(&from, &to);
        } else {
            std::fs::copy(&from, &to)
                .unwrap_or_else(|err| panic!("failed to sync {}: {}", from.display(), err));
            println!("cargo:rerun-if-changed={}", from.display());
        }
    }
}

fn main() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set");
    let repo = Path::new(&manifest_dir).join("..");

    // The source repo uses the same installed-copy layout Setup seeds into
    // managed projects (bram-bundled-skills). .claude/skills can hold other
    // skills, so nothing there is removed.
    mirror_dir(&repo.join("app/skills"), &repo.join(".claude/skills"));

    // conventions-core-and-reference-split: the source repo's CLAUDE.md imports
    // app/__shell/conventions.md live, and its when-to-read pointers name
    // .claude/bram-reference/<name>.md -- the path Setup seeds in managed
    // projects. Mirroring makes one pointer path resolve everywhere. The folder
    // is git-ignored build output, removed first so a deleted source leaves
    // nothing behind. Unstamped: this is the canonical text, not a seed.
    let reference = repo.join(".claude/bram-reference");
    let _ = std::fs::remove_dir_all(&reference);
    mirror_dir(&repo.join("app/__shell/reference"), &reference);

    tauri_build::build()
}

# Releasing Bram

Debug builds are the shipping format. The Rust host is large and
carries most of Bram's logic (the PTY, the loopback server, git and
session queries, the Worklist gate and its guards). The pane runs on
XMLUI's TypeScript runtime in the WebView, which is identical between
debug and release. The audience is XMLUI developers,
who benefit from devtools being accessible. Don't propose `cargo build
--release`, code signing, notarization, or installer pipelines.

It's fine to leave `#[cfg(debug_assertions)]` gates in code (e.g.,
`open_devtools`) — they work in the only build we ship.

## Cutting a release

```
scripts/bump.sh 0.1.18
```

This is the atomic release entry point: bumps `src-tauri/Cargo.toml`
+ `src-tauri/tauri.conf.json` to the given version, runs `cargo build`
to refresh `Cargo.lock`, commits as `Release v0.1.18`, creates the
`v0.1.18` tag locally, pushes both commits and tag to `origin`, and
dispatches `.github/workflows/build.yml` against the new tag.

Flags:

- `--no-push` — commit and tag locally only; skip push and workflow
  dispatch. Useful for staging the release commit while you write
  release notes.
- `--branch=<name>` — expected current branch (default `main`). Errors
  out if you're on a different branch.

## Manual fallback

Use when `bump.sh` doesn't fit — re-tagging an existing commit,
dispatching the workflow against an existing tag, etc.

1. Bump `version` in `src-tauri/Cargo.toml` and
   `src-tauri/tauri.conf.json`.
2. `cargo build` to refresh `Cargo.lock`.
3. Commit, then `git tag vX.Y.Z <release-commit>` locally.
4. Push commits via the agent-tools "Push N unpushed commits" button,
   then `git push origin vX.Y.Z` for the tag separately. **The push
   button does not follow tags** — `git ls-remote --tags origin vX.Y.Z`
   after clicking it will return empty until you push the tag
   explicitly.
5. Dispatch `.github/workflows/build.yml` from the GitHub Actions UI
   (or `gh workflow run build.yml -f tag=vX.Y.Z -R judell/bram`)
   with the tag string. The workflow is `workflow_dispatch` only — it
   builds debug binaries for linux-amd64, macos-arm64, macos-intel,
   and windows-amd64, generates SHA256SUMS, and attaches `install.sh`
   / `install.ps1`.

## Release notes

**Who does what.** Jon runs `bump.sh`. The agent writes the notes in
`~/Desktop/release.md`, keeping `# Bram v<VERSION>` as the title, and
Jon pastes them over the placeholder line at the top of the GitHub
release. The rest of the body comes from
`.github/release-body-template.md`, folded: Install (with the
prerequisite), Audit-friendly manual install, All commits since the
previous release, and Troubleshooting.

**Shape: foldable** (Jon, v0.9.1: "Let's go with a foldable format for
the release notes"). What a reader needs to decide whether to update
stays visible; the detail folds, the way forge posts do
(`.claude/bram-reference/environment.md` §Forge posts in details-summary
form).

1. **Visible:** a lead that says what the release means for users,
   headed by the change that matters most to them. Then the commit count
   and the issues it refs, any first-launch warning in bold, and a
   numbered list with one bold claim per section.
2. **Folded:** one `<details>` per section, by user-facing change, not
   by commit, with `<summary><b>N. Name</b></summary>` numbered to match
   the list. Then `<summary>Known rough edges</summary>` as the last
   fold.
3. **Visible:** `### Credits`.

Open with `# Bram v<VERSION>`, never a "Release notes" heading: the page
is the release notes, so the heading names the release (Jon, 2026-11-26).
Leave a blank line after each `<summary>`, or GitHub won't render the
Markdown inside. Write issue references as `[#N](url)`, and an upstream
one as `[xmlui#N](url)`. A feature that grew over several releases is
told whole, with a line saying which parts shipped before.

```markdown
# Bram v<VERSION>

<lead paragraph(s)>

<N> commits since v<PREV>. Refs [#N](https://github.com/judell/bram/issues/N).

**<first-launch warning, if any>**

1. **<claim for section 1>**
2. **<claim for section 2>**

<details>
<summary><b>1. <Section name></b></summary>

- **<bold claim>.** <detail>
</details>

<details>
<summary>Known rough edges</summary>

- **<rough edge>.** <detail>
</details>

### Credits

- **<Display Name> (@login)** <what they did>
```

Preview before posting: render the notes through GitHub's own renderer
(`gh api markdown` with `mode: gfm`) and open the HTML, so the folds are
seen as GitHub draws them.

**Readiness, before the notes are final:**

- all tests pass (`cargo test` in `src-tauri/`);
- `cargo fmt --check` is clean;
- CI has passed on the tip;
- nothing is unpushed;
- the tracked tree is clean (`bump.sh` refuses a dirty tree; an
  installed `.claude/bram-reference/` copy that Setup refreshed counts);
- the issues the notes list as closed really are closed.

After any Push-button rebase, expect `bump.sh` to warn about
worklist-history entries whose commits aren't ancestors of `HEAD`
(#277). That's expected, not a failure.

**Credits,** gathered from the record, not from memory (added in
v0.7.0, when Bram gained real collaborators):

- **Code:** `git log --format='%h %an %s' v<prev>..v<new>`, minus the
  maintainer's own commits. Group by contributor and pull request, and
  describe what each contribution does.
- **Reports and discussion:** everyone except the maintainer who
  - opened an issue in the cycle:
    `gh issue list --state all --search "created:>=<prev tag date>"`;
  - or commented on an issue or pull request since the previous tag:
    `gh api "repos/judell/bram/issues/comments?since=<prev tag ISO time>"`.

  Name each person, list the issues they raised or discussed, and say
  which ones this release fixes.
- **Names:** use the display name from `gh api users/<login>`. When a
  profile has none, use the name the maintainer uses for that person,
  plus their handle.
- **Scope:** the bram repository only, unless the maintainer names
  other places.

## Testing the update banner

The `/__app-info` route reads the current version from
`CARGO_PKG_VERSION` and compares it against the latest GitHub release.
To exercise the banner UI before actually cutting a new release, launch
with `BRAM_FAKE_CURRENT=0.0.1 cargo run` — the env var
substitutes for the real package version in both the comparison and
the response's `current` field, so `has_update` flips to `true`
against whatever the real GitHub latest is, and the banner renders.
The result is cached per process, so set the env var before launch
and restart to re-test with a different fake value.

## Bram rename audit

The transition from the old name, `xmlui-desktop`, ended with 1.0: Bram no
longer accepts it.

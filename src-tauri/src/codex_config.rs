//! Bram's two blocks in Codex's config.toml: reading, writing and checking them.

use super::{
    fold_scope_path, guard, managed_block_range, write_template_if_changed,
    ENHANCE_CODEX_INSTR_MARKER_END, ENHANCE_CODEX_INSTR_MARKER_START,
    ENHANCE_CODEX_TOML_MARKER_END, ENHANCE_CODEX_TOML_MARKER_START, SETUP_AGAIN,
};
#[cfg(test)]
use super::{setup_notices, test_scratch};
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

// Compact high-priority gate prose embedded in the Bram binary. Keep detailed
// lifecycle rules in app/__shell/conventions.md to avoid drift.
const ENHANCE_CODEX_GATE_PROSE: &str = "bram worklist gate. \
Use the worklist for material file/code changes unless the user explicitly \
opts out in a way the runtime guard allows. Mutations outside approved items \
are blocked by a PreToolUse hook installed under ~/.bram. On approved:, drop:, \
or iterate: turns, drive the Bram lifecycle through the filesystem channel: \
write .worklist-intent.json ({nonce, route, body}) in Bram's state folder \
(.bram/) and read the host's reply from \
.worklist-result.json in Bram's state folder, matching your nonce. Do \
not silently continue after a missing result or an ok:false reply. The gate is \
two-stage: an approved: on a proposed (TO APPLY) item means make the edits, \
then advance via route worklist-mutate with body {op:advance, ids, \
status:applied}. An approved: on an applied (TO COMMIT) item means commit via \
route worklist-commit with body {ids, message}; the host stages only those \
items files, commits, AND prunes them, so do not run raw git add/commit and do \
not prune by hand. The exact routes, intent/result shapes, opt-out, and \
transition rules are canonical in .claude/bram-conventions.md (relative to the \
project root; in the Bram source repo, which has no such file, read \
app/__shell/conventions.md instead). Do not duplicate or guess those details from this abbreviated \
instruction.";

// The file reads, and Setup would leave its instructions as they are: Bram's
// block is current, or rightly left out beside the user's own.
pub(crate) fn codex_instr_block_current(config_path: &Path) -> bool {
    std::fs::read_to_string(config_path).is_ok_and(|disk| {
        toml::from_str::<toml::Table>(&disk).is_ok()
            && codex_instr_additions_moved_out(&disk)
                .is_ok_and(|own| codex_config_with_instructions(&own).is_ok_and(|next| next == own))
    })
}

// Fewer events than Claude registers: Codex asks the user to review
// every new hook event ("Hooks need review"), so Bram registers only those the
// guard and the menus need (docs/decisions/2026-10-27-bram-chooses-the-session.md).
pub(crate) fn codex_hook_toml_block(guard_link: Option<&Path>) -> Option<String> {
    // retire-python-hooks-rust-only: the block references only the
    // bram-guard link — no interpreter, no scripts — so it resolves on a
    // Python-less machine (#247). No link, no block (run_enhance errors out
    // on the Claude side before this can strand a project guardless).
    let link = guard_link?;
    // Codex runs hooks through PowerShell on Windows, which needs its call
    // operator before a quoted path.
    let call = if cfg!(windows) { "& " } else { "" };
    let command = |hook: &str| format!("{call}{}", guard::guard_hook_command(link, hook));
    let command_line = command("codex-worklist");
    let menu_command_line = command("codex-permission-menu");
    Some(format!(
        "{start}\n\
         [[hooks.PreToolUse]]\n\
         matcher = \"^(apply_patch|Bash|Write|Edit|mcp__.*|collaborationspawn_agent|collaborationfollowup_task|collaborationsend_message)$\"\n\
         \n\
         [[hooks.PreToolUse.hooks]]\n\
         type = \"command\"\n\
         command = {command_quoted}\n\
         timeout = 10\n\
         statusMessage = \"Bram worklist guard\"\n\
         \n\
         [[hooks.PermissionRequest]]\n\
         matcher = \"^(Bash|apply_patch|Write|Edit|mcp__.*)$\"\n\
         \n\
         [[hooks.PermissionRequest.hooks]]\n\
         type = \"command\"\n\
         command = {menu_command_quoted}\n\
         timeout = 2\n\
         statusMessage = \"Bram permission menu\"\n\
         \n\
         [[hooks.PostToolUse]]\n\
         matcher = \"^(Bash|apply_patch|Write|Edit|mcp__.*)$\"\n\
         \n\
         [[hooks.PostToolUse.hooks]]\n\
         type = \"command\"\n\
         command = {menu_command_quoted}\n\
         timeout = 2\n\
         statusMessage = \"Bram permission menu clear\"\n\
         {end}",
        start = ENHANCE_CODEX_TOML_MARKER_START,
        end = ENHANCE_CODEX_TOML_MARKER_END,
        command_quoted = toml_basic_string(&command_line),
        menu_command_quoted = toml_basic_string(&menu_command_line),
    ))
}

fn normalize_codex_hook_block_for_currentness(block: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut skipping_hooks_state = false;
    for line in block.lines() {
        let trimmed = line.trim();
        let is_hooks_state_table =
            trimmed == "[hooks.state]" || trimmed.starts_with("[hooks.state.");
        if is_hooks_state_table {
            while kept.last().map(|l| l.trim().is_empty()).unwrap_or(false) {
                kept.pop();
            }
            skipping_hooks_state = true;
            continue;
        }
        if skipping_hooks_state {
            if trimmed == ENHANCE_CODEX_TOML_MARKER_END {
                skipping_hooks_state = false;
            } else if trimmed.starts_with('[') {
                skipping_hooks_state = false;
            } else {
                continue;
            }
        }
        kept.push(line);
    }
    kept.join("\n")
}

// issue-443 (D): Codex records a hook switched off as `enabled = false` in its
// `[hooks.state."<config path>:<event>:<group>:<index>"]` table. Andrew's run
// (Codex 0.147, Windows) left one on Bram's PreToolUse guard after Bram's own
// keystrokes toggled it in Codex's hooks screen, and every status surface
// still said the hooks were installed. The format is from his report: no 0.162
// specimen of a disabled hook has been captured. The state name of each event
// Bram registers, with its table header.
const CODEX_BRAM_HOOK_EVENTS: &[(&str, &str)] = &[
    ("pre_tool_use", "[[hooks.PreToolUse]]"),
    ("permission_request", "[[hooks.PermissionRequest]]"),
    ("post_tool_use", "[[hooks.PostToolUse]]"),
];

fn codex_hooks_state_key(line: &str) -> Option<&str> {
    let key = line
        .trim()
        .strip_prefix("[hooks.state.")?
        .strip_suffix(']')?;
    // Codex writes Windows paths as TOML literal strings so backslashes
    // need no escaping. Both quote styles are valid hook-state keys.
    key.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| key.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
}

// Bram's own hooks as `(event, group)`. A group counts that event's tables
// from the top of the file, so the user's hooks above Bram's block move it.
fn codex_bram_hook_groups(config: &str) -> Vec<(&'static str, usize)> {
    let Ok(Some(block)) = toml_block_range(
        config,
        ENHANCE_CODEX_TOML_MARKER_START,
        ENHANCE_CODEX_TOML_MARKER_END,
    ) else {
        return Vec::new();
    };
    CODEX_BRAM_HOOK_EVENTS
        .iter()
        .map(|(event, table)| {
            let above = config[..block.start]
                .lines()
                .filter(|l| l.split('#').next().unwrap_or("").trim() == *table)
                .count();
            (*event, above)
        })
        .collect()
}

// The event a hooks.state key names, when it is one of Bram's own hooks: a
// hook of the user's on the same event, in this file or another, is not.
fn codex_key_bram_event(
    key: &str,
    config_path: &Path,
    ours: &[(&'static str, usize)],
) -> Option<&'static str> {
    let mut parts = key.rsplitn(4, ':');
    let (hook, group, event, path) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    // A basic-string key escapes its backslashes.
    let path = fold_scope_path(&path.replace("\\\\", "\\"));
    let same_file = |c: &Path| {
        let c = fold_scope_path(&c.to_string_lossy());
        path == c || (c.as_bytes().get(1) == Some(&b':') && path.eq_ignore_ascii_case(&c))
    };
    if hook != "0"
        || !(same_file(config_path)
            || std::fs::canonicalize(config_path).map_or(false, |c| same_file(&c)))
    {
        return None;
    }
    ours.iter()
        .find(|(e, g)| *e == event && group.parse() == Ok(*g))
        .map(|(e, _)| *e)
}

fn is_enabled_false(line: &str) -> bool {
    let squashed: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    squashed == "enabled=false"
}

// The hooks.state keys of Bram's hooks Codex has switched off.
fn codex_disabled_bram_hooks(config: &str, config_path: &Path) -> Vec<String> {
    let ours = codex_bram_hook_groups(config);
    let mut out: Vec<String> = Vec::new();
    let mut current: Option<&str> = None;
    for line in config.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            current = codex_hooks_state_key(t)
                .filter(|k| codex_key_bram_event(k, config_path, &ours).is_some());
            continue;
        }
        if let Some(key) = current {
            if is_enabled_false(t) && !out.iter().any(|k| k == key) {
                out.push(key.to_string());
            }
        }
    }
    out
}

// Setup's repair: drop those `enabled = false` lines wherever they sit (inside
// Bram's marker block the rewrite already drops them; outside it, only this
// does), so running Setup switches Bram's guard back on.
fn strip_disabled_bram_hook_flags(config: &str, config_path: &Path) -> String {
    let ours = codex_bram_hook_groups(config);
    let mut out: Vec<&str> = Vec::new();
    let mut in_bram_state = false;
    // Each line keeps its own ending: a CRLF file stays CRLF.
    for line in config.split_inclusive('\n') {
        let t = line.trim();
        if t.starts_with('[') {
            in_bram_state = codex_hooks_state_key(t).map_or(false, |k| {
                codex_key_bram_event(k, config_path, &ours).is_some()
            });
        } else if in_bram_state && is_enabled_false(t) {
            continue;
        }
        out.push(line);
    }
    out.concat()
}

#[cfg(test)]
mod codex_disabled_hook_tests {
    use super::*;
    const WIN: &str = r"C:\Users\a\.codex\config.toml";
    const FLAG: &str = "trusted_hash = \"sha256:x\"\nenabled = false\n";

    // Bram's block with one hook of the user's above it on the same event,
    // so Bram's PreToolUse is group 1. Then a state table per key, each off.
    fn config(keys: &[&str]) -> String {
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link)).expect("block");
        let state: String = keys
            .iter()
            .map(|k| format!("\n[hooks.state.{k}]\n{FLAG}"))
            .collect();
        format!(
            "[[hooks.PreToolUse]]\nmatcher = \"Bash\"\n\n{block}\n{state}\n[tui]\nenabled = false\n"
        )
    }

    // A hook of the user's that Codex has off stays off: on the same event in
    // this file, in another file, or a second command under Bram's matcher.
    #[test]
    fn only_brams_own_hooks_are_found_and_switched_back_on() {
        let ours = [
            r"'C:\Users\a\.codex\config.toml:pre_tool_use:1:0'",
            r#""C:\\Users\\a\\.codex\\config.toml:post_tool_use:0:0""#,
        ];
        let theirs = [
            r"'C:\Users\a\.codex\config.toml:pre_tool_use:0:0'",
            r"'C:\Users\a\.codex\config.toml:pre_tool_use:1:1'",
            r"'C:\Users\a\.codex\hooks.json:permission_request:0:0'",
            r"'D:\app\.codex\config.toml:post_tool_use:0:0'",
        ];
        let win = Path::new(WIN);
        let cfg = config(&[&ours[..], &theirs[..]].concat());
        assert_eq!(codex_disabled_bram_hooks(&cfg, win).len(), 2);
        let fixed = strip_disabled_bram_hook_flags(&cfg, win);
        assert!(codex_disabled_bram_hooks(&fixed, win).is_empty());
        // The user's four, and the [tui] flag, which is no hook's.
        assert_eq!(fixed.matches("enabled = false").count(), 5, "{fixed}");
        assert_eq!(fixed.matches("trusted_hash").count(), 6);
        assert_eq!(
            codex_untrusted_bram_hooks(&cfg, win),
            ["permission_request"]
        );
        assert!(codex_disabled_bram_hooks(&config(&theirs), win).is_empty());
        assert_eq!(codex_untrusted_bram_hooks(&config(&theirs), win).len(), 3);
        assert_eq!(strip_disabled_bram_hook_flags("a = 1\n", win), "a = 1\n");
    }
}

// codex-hook-trust-survives-setup-and-is-visible: Codex records hook trust
// as `[hooks.state."<path>:<event>:<g>:<i>"]` tables holding `trusted_hash`,
// and inserts them after the last hooks table -- inside Bram's marker block
// (Jon's 2026-08-22 backup). Setup rewrites that block whole, so every
// Setup run, from ANY Bram instance (the config is global), discarded the
// trust and Codex silently stopped running Bram's hooks: 2026-10-17 05:06Z,
// a demo instance's auto-setup (codexNeeded=true wrote=10) did exactly this.
// These lift the tables out of the old block so the rewrite keeps them.
fn codex_hooks_state_tables(block: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut in_state = false;
    for line in block.lines() {
        let t = line.trim();
        if t == ENHANCE_CODEX_TOML_MARKER_END {
            break;
        }
        if t.starts_with('[') {
            in_state = t == "[hooks.state]" || t.starts_with("[hooks.state.");
        }
        if in_state {
            out.push(line);
        }
    }
    while out.last().map_or(false, |l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n")
}

// `block` with `state` placed just before its end marker.
fn codex_block_with_state(block: &str, state: &str) -> String {
    if state.trim().is_empty() {
        return block.to_string();
    }
    match block.rfind(ENHANCE_CODEX_TOML_MARKER_END) {
        Some(i) => format!("{}\n{}\n{}", block[..i].trim_end(), state, &block[i..]),
        None => block.to_string(),
    }
}

// The events Bram registers that have no trust record: Codex won't run
// those hooks until the user trusts them in Codex. Format from Codex 0.148
// (the backup) and #443 (0.147); no 0.162 specimen of a trust write.
pub(crate) fn codex_untrusted_bram_hooks(config: &str, config_path: &Path) -> Vec<&'static str> {
    let ours = codex_bram_hook_groups(config);
    let mut trusted: Vec<&'static str> = Vec::new();
    let mut current: Option<&str> = None;
    for line in config.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            current = codex_hooks_state_key(t);
            continue;
        }
        if let Some(key) = current {
            let squashed: String = t.chars().filter(|c| !c.is_whitespace()).collect();
            if squashed.starts_with("trusted_hash=") {
                trusted.extend(codex_key_bram_event(key, config_path, &ours));
            }
        }
    }
    CODEX_BRAM_HOOK_EVENTS
        .iter()
        .map(|(ev, _)| *ev)
        .filter(|ev| !trusted.contains(ev))
        .collect()
}

#[cfg(test)]
mod codex_hook_trust_tests {
    use super::*;
    const STATE: &str = "[hooks.state]\n\n[hooks.state.\"/Users/example/.codex/config.toml:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:pre\"\n\n[hooks.state.\"/Users/example/.codex/config.toml:permission_request:0:0\"]\ntrusted_hash = \"sha256:perm\"\n\n[hooks.state.\"/Users/example/.codex/config.toml:post_tool_use:0:0\"]\ntrusted_hash = \"sha256:post\"";

    #[test]
    fn windows_literal_keys_report_trust_and_disabled_hooks() {
        // Shape captured from Jon's Windows config, 2026-10-28 (#455).
        let state = r#"[hooks.state.'C:\Users\jon\.codex\config.toml:pre_tool_use:0:0']
trusted_hash = "sha256:pre"
enabled = false
[hooks.state.'C:\Users\jon\.codex\config.toml:permission_request:0:0']
trusted_hash = "sha256:perm"
[hooks.state.'C:\Users\jon\.codex\config.toml:post_tool_use:0:0']
trusted_hash = "sha256:post"
"#;
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link)).expect("block");
        let config = codex_block_with_state(&block, state);
        let win = Path::new(r"C:\Users\jon\.codex\config.toml");
        assert!(codex_untrusted_bram_hooks(&config, win).is_empty());
        assert_eq!(codex_disabled_bram_hooks(&config, win).len(), 1);
        let repaired = strip_disabled_bram_hook_flags(&config, win);
        assert!(codex_disabled_bram_hooks(&repaired, win).is_empty());
        assert!(codex_untrusted_bram_hooks(&repaired, win).is_empty());
        let partial = config.replace("trusted_hash = \"sha256:post\"", "");
        assert_eq!(
            codex_untrusted_bram_hooks(&partial, win),
            vec!["post_tool_use"]
        );
        assert_eq!(codex_hooks_state_tables(state), state.trim_end());
        assert!(codex_hooks_state_key("[hooks.state.'mismatched\"]").is_none());
        assert!(codex_hooks_state_key("[hooks.state.unquoted]").is_none());
    }

    fn block_with_state() -> String {
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link)).expect("block");
        codex_block_with_state(&block, STATE)
    }

    #[test]
    fn trust_tables_round_trip_through_a_rewrite() {
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let fresh = codex_hook_toml_block(Some(&link)).expect("block");
        let old = block_with_state();
        let lifted = codex_hooks_state_tables(&old);
        assert_eq!(lifted, STATE);
        // Rewriting a current block with its trust carried over changes nothing.
        assert_eq!(codex_block_with_state(&fresh, &lifted), old);
        // And the result still reads as current.
        assert_eq!(normalize_codex_hook_block_for_currentness(&old), fresh);
    }

    #[test]
    fn untrusted_lists_the_events_without_a_hash() {
        let config = Path::new("/Users/example/.codex/config.toml");
        assert!(codex_untrusted_bram_hooks(&block_with_state(), config).is_empty());
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let bare = codex_hook_toml_block(Some(&link)).expect("block");
        assert_eq!(codex_untrusted_bram_hooks(&bare, config).len(), 3);
        let partial = bare.replace(
            ENHANCE_CODEX_TOML_MARKER_END,
            "[hooks.state.\"/Users/example/.codex/config.toml:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:x\"\n# bram:end",
        );
        assert_eq!(
            codex_untrusted_bram_hooks(&partial, config),
            vec!["permission_request", "post_tool_use"]
        );
    }
}

pub(crate) fn codex_hook_block_current(config_path: &Path, guard_link: Option<&Path>) -> bool {
    // No installable link means no valid expected block, so an installed
    // block (necessarily broken) reads as stale/unregistered.
    let Some(expected) = codex_hook_toml_block(guard_link) else {
        return false;
    };
    let Ok(disk) = std::fs::read_to_string(config_path) else {
        return false;
    };
    // issue-443: a Bram hook Codex has switched off is not current, whatever
    // the block says, so Status reads needs-setup and Setup repairs it.
    if !codex_disabled_bram_hooks(&disk, config_path).is_empty() {
        return false;
    }
    // Only Bram's own tables are compared, not what Codex added among them.
    let Ok(disk) = codex_hook_additions_moved_out(&disk) else {
        return false;
    };
    toml_block_range(
        &disk,
        ENHANCE_CODEX_TOML_MARKER_START,
        ENHANCE_CODEX_TOML_MARKER_END,
    )
    .ok()
    .flatten()
    .is_some_and(|range| normalize_codex_hook_block_for_currentness(&disk[range]) == expected)
}

#[cfg(test)]
mod codex_hook_currentness_tests {
    use super::*;

    fn write_temp_config(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "bram-codex-hook-currentness-{}-{}",
            std::process::id(),
            name
        ));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("config.toml");
        std::fs::write(&path, body).expect("write temp codex config");
        path
    }

    #[test]
    fn codex_hook_block_is_rust_only_and_link_gated() {
        // retire-python-hooks-rust-only: the block references only the
        // bram-guard link (no interpreter, no scripts, no shadow entries)
        // and does not exist without the link.
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link)).expect("block with link");
        assert!(block.contains("guard codex-worklist"), "{block}");
        for name in [
            "collaborationspawn_agent",
            "collaborationfollowup_task",
            "collaborationsend_message",
        ] {
            assert!(block.contains(name));
        }
        assert!(block.contains("guard codex-permission-menu"), "{block}");
        assert!(!block.contains(".py"), "{block}");
        assert!(!block.contains("shadow"), "{block}");
        assert!(!block.contains("--authority"), "{block}");
        assert!(codex_hook_toml_block(None).is_none());
    }

    #[test]
    fn codex_hook_currentness_allows_trusted_hook_state_inside_marker_block() {
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link)).expect("block");
        let with_state = block.replace(
            ENHANCE_CODEX_TOML_MARKER_END,
            "[hooks.state]\n\n[hooks.state.\"/Users/example/.codex/config.toml:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:pre\"\n\n[hooks.state.\"/Users/example/.codex/config.toml:permission_request:0:0\"]\ntrusted_hash = \"sha256:permission\"\n# bram:end",
        );
        let config_path = write_temp_config("trusted-state", &with_state);
        assert!(codex_hook_block_current(&config_path, Some(&link)));
    }

    #[test]
    fn codex_hook_currentness_rejects_stale_extra_hook_table() {
        let link = PathBuf::from("/Users/example/.bram/bram-guard");
        let block = codex_hook_toml_block(Some(&link))
            .expect("block")
            .replace(
                ENHANCE_CODEX_TOML_MARKER_END,
                "[[hooks.PermissionDenied]]\nmatcher = \"^(Bash|apply_patch|Write|Edit|mcp__.*)$\"\n\n[[hooks.PermissionDenied.hooks]]\ntype = \"command\"\ncommand = \"/Users/example/.bram/codex-permission-menu-hook.py\"\ntimeout = 2\nstatusMessage = \"Bram permission menu clear\"\n# bram:end",
            );
        let config_path = write_temp_config("stale-extra", &block);
        assert!(!codex_hook_block_current(&config_path, Some(&link)));
    }

    #[cfg(windows)]
    #[test]
    fn windows_codex_hook_block_uses_powershell_call_operator() {
        let link = PathBuf::from("C:\\Users\\jon\\.bram\\bram-guard.exe");
        let block = codex_hook_toml_block(Some(&link)).expect("block");
        assert!(
            block.contains(
                "command = \"& \\\"C:\\\\Users\\\\jon\\\\.bram\\\\bram-guard.exe\\\" guard codex-worklist\""
            ),
            "{block}"
        );
    }
}

// Bram's blocks in Codex's config.toml: the hook block and the
// `developer_instructions` scalar. As with the instruction files (issue-396),
// a config that can't be read, or a block whose end marker is lost, leaves
// the file as it is and is reported in `skipped`: the rest is the user's
// model, MCP servers and hook trust.
pub(crate) fn install_codex_config(
    config_path: &Path,
    guard_link: Option<&Path>,
    wrote: &mut Vec<String>,
    skipped: &mut Vec<String>,
) -> Result<(), String> {
    let existing = match std::fs::read_to_string(config_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            skipped.push(format!(
                "{} (read error: {}; left untouched). Save it as UTF-8, {}",
                config_path.display(),
                e,
                SETUP_AGAIN
            ));
            return Ok(());
        }
    };
    // retire-python-hooks-rust-only: no Python scripts are installed to
    // ~/.bram; the config block references only the bram-guard link.
    let hook_block = codex_hook_toml_block(guard_link);
    let new_content = match codex_config_with_hooks(&existing, config_path, hook_block.as_deref())
        .and_then(|text| codex_config_with_instructions(&text))
    {
        Ok(text) => text,
        Err(reason) => {
            skipped.push(format!("{} ({})", config_path.display(), reason));
            return Ok(());
        }
    };
    // Codex won't start on a config it can't read, so none is written.
    if let Err(added) = toml::from_str::<toml::Table>(&new_content) {
        let why = match toml::from_str::<toml::Table>(&existing) {
            Err(theirs) => {
                let line = theirs
                    .span()
                    .map_or(1, |span| existing[..span.start].matches('\n').count() + 1);
                format!("not valid TOML, line {line}: {}", theirs.message())
            }
            Ok(_) => format!(
                "Bram's settings can't be added beside yours: {}",
                added.message()
            ),
        };
        skipped.push(format!(
            "{} ({why}; left untouched. Fix it, {SETUP_AGAIN})",
            config_path.display()
        ));
        return Ok(());
    }
    if codex_own_instructions(&new_content).is_some() {
        skipped.push(format!(
            "{} (you set developer_instructions yourself, so Setup left Bram's out and Codex won't get them from this file; it still reads AGENTS.md. To use Bram's, remove yours, {SETUP_AGAIN})",
            config_path.display()
        ));
    }
    // issue-443: switch Bram's own hooks back on if Codex recorded them off.
    let disabled = codex_disabled_bram_hooks(&existing, config_path);
    if !disabled.is_empty() {
        skipped.push(format!(
            "re-enabled Bram hook(s) Codex had switched off: {}",
            disabled.join(", ")
        ));
    }
    if hook_block.is_none() {
        skipped.push("bram-guard link not installed; Codex hook block removed".to_string());
    }
    if let Some(parent) = config_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("create {}: {}", parent.display(), e))?;
    }
    write_template_if_changed(config_path, new_content.as_bytes(), wrote)
}

// Matcher covers codex's canonical apply_patch + Bash, the Claude-style
// Write/Edit aliases codex accepts, and any MCP tool (mcp__<server>__<tool>).
// The MCP surface matters: a user with [mcp_servers.filesystem] configured
// can route file edits through mcp__filesystem__write_text_file / edit_file
// and bypass apply_patch entirely. The guard branches by tool_name
// and only blocks MCP calls whose names signal mutation (write/edit/create/
// delete/move/...).
//
// The pre-emptive nudge (was UserPromptSubmit injection earlier) is now
// carried by `developer_instructions` at top-level config — verified to
// be rendered in the developer-role context part, higher priority than
// AGENTS.md (which is user-role). codex_config_with_instructions
// adds that field; this function only adds the runtime backstop.
//
// `block` None means no bram-guard link: no valid hook commands exist, so any
// previously installed block (its commands would fail per call) goes.
// run_enhance errors out on the Claude side before reaching here, so that arm
// is defensive.
fn codex_config_with_hooks(
    existing: &str,
    config_path: &Path,
    block: Option<&str>,
) -> Result<String, String> {
    let (start, end) = (
        ENHANCE_CODEX_TOML_MARKER_START,
        ENHANCE_CODEX_TOML_MARKER_END,
    );
    let cleaned = strip_disabled_bram_hook_flags(existing, config_path);
    let cleaned = codex_hook_additions_moved_out(&cleaned)?;
    let Some(block) = block else {
        return strip_marker_block(&cleaned, start, end);
    };
    Ok(match toml_block_range(&cleaned, start, end)? {
        Some(range) => {
            // codex-hook-trust-survives-setup-and-is-visible: keep the
            // trust records Codex wrote inside the old block.
            let state = codex_hooks_state_tables(&cleaned[range.clone()]);
            let mut s = cleaned;
            s.replace_range(range, &codex_block_with_state(block, &state));
            s
        }
        None if cleaned.trim().is_empty() => format!("{}\n", block),
        // After the user's text as it stands, line endings and all.
        None if cleaned.ends_with("\n\n") || cleaned.ends_with("\n\r\n") => {
            format!("{cleaned}{block}\n")
        }
        None if cleaned.ends_with('\n') => format!("{cleaned}\n{block}\n"),
        None => format!("{cleaned}\n\n{block}\n"),
    })
}

fn codex_config_with_instructions(existing: &str) -> Result<String, String> {
    let (start, end) = (
        ENHANCE_CODEX_INSTR_MARKER_START,
        ENHANCE_CODEX_INSTR_MARKER_END,
    );
    let existing = &codex_instr_additions_moved_out(existing)?;
    // TOML takes a key once: beside the user's own, Bram's block is left out
    // (and one an earlier Setup added goes).
    if codex_own_instructions(existing).is_some() {
        return strip_marker_block(existing, start, end);
    }
    let block = format!(
        "{start}\ndeveloper_instructions = {body}\n{end}",
        body = toml_basic_string(ENHANCE_CODEX_GATE_PROSE),
    );
    Ok(match toml_block_range(existing, start, end)? {
        Some(range) => {
            let mut s = existing.to_string();
            // The same block with CRLF endings is current.
            if s[range.clone()].replace("\r\n", "\n") != block {
                s.replace_range(range, &block);
            }
            s
        }
        None if existing.trim().is_empty() => format!("{}\n", block),
        // Prepend at top of file. developer_instructions is a top-level scalar
        // and TOML requires those before any [section] table.
        None => {
            // A byte-order mark stays first.
            let rest = existing.trim_start_matches('\u{feff}');
            let bom = &existing[..existing.len() - rest.len()];
            format!("{bom}{block}\n\n{}", rest.trim_start_matches('\n'))
        }
    })
}

// The top-level `developer_instructions` the user set themselves: the one
// outside Bram's blocks. None too when the rest doesn't read as TOML.
pub(crate) fn codex_own_instructions(config: &str) -> Option<toml::Value> {
    #[derive(serde::Deserialize)]
    struct Config {
        developer_instructions: Option<toml::Value>,
    }
    let rest = strip_marker_block(
        config,
        ENHANCE_CODEX_INSTR_MARKER_START,
        ENHANCE_CODEX_INSTR_MARKER_END,
    )
    .ok()?;
    toml::from_str::<Config>(&rest).ok()?.developer_instructions
}

// One header or `key = value` of a config.toml, through the end of its line.
struct TomlStatement {
    start: usize,
    end: usize,
    // The header's name, or the key's, decoded.
    path: Vec<String>,
    header: bool,
}

// Where the headers and keys are, so a `[` inside a string or a list is not
// taken for a table.
fn toml_statements(content: &str) -> Vec<TomlStatement> {
    use toml_parser::parser::{parse_document, Event, EventKind as Kind};
    let source = toml_parser::Source::new(content);
    let mut events: Vec<Event> = Vec::new();
    parse_document(&source.lex().into_vec(), &mut events, &mut ());
    let mut out: Vec<TomlStatement> = Vec::new();
    let (mut open, mut naming, mut depth) = (false, false, 0usize);
    for event in events {
        let span = event.span();
        match event.kind() {
            Kind::Whitespace | Kind::Comment => {}
            Kind::Newline if depth == 0 => open = false,
            Kind::Newline => {}
            kind => {
                let header = matches!(kind, Kind::StdTableOpen | Kind::ArrayTableOpen);
                if !open {
                    let start = content[..span.start()].rfind('\n').map_or(0, |i| i + 1);
                    out.push(TomlStatement {
                        start,
                        end: content.len(),
                        path: Vec::new(),
                        header,
                    });
                    (open, naming) = (true, true);
                }
                match kind {
                    Kind::ArrayOpen | Kind::InlineTableOpen => depth += 1,
                    Kind::ArrayClose | Kind::InlineTableClose => depth = depth.saturating_sub(1),
                    Kind::KeyValSep | Kind::StdTableClose | Kind::ArrayTableClose => naming = false,
                    Kind::SimpleKey if naming => {
                        let mut name = std::borrow::Cow::Borrowed("");
                        if let (Some(raw), Some(last)) = (source.get(&event), out.last_mut()) {
                            raw.decode_key(&mut name, &mut ());
                            last.path.push(name.into_owned());
                        }
                    }
                    _ => {}
                }
            }
        }
        if let (Kind::Newline, 0, Some(last)) = (event.kind(), depth, out.last_mut()) {
            last.end = last.end.min(span.end());
        }
    }
    out
}

// Codex adds a table after the last one in the file, and a top-level key after
// the last one above the first table. Bram's end markers are comments, so both
// can land inside Bram's blocks, which Setup rewrites whole. This moves what
// `own` doesn't claim to just below the block, text and order as they were.
fn codex_additions_moved_out(
    config: &str,
    start: &str,
    end: &str,
    own: impl Fn(&str, &[TomlStatement]) -> Vec<bool>,
) -> Result<String, String> {
    let Some(block) = toml_block_range(config, start, end)? else {
        return Ok(config.to_string());
    };
    let after_line = |at: usize| config[at..].find('\n').map_or(config.len(), |i| at + i + 1);
    let mut statements = toml_statements(config);
    let mut after = statements.split_off(statements.partition_point(|s| s.start < block.end));
    let inside = statements.split_off(statements.partition_point(|s| s.start < block.start));
    let (mut kept, mut moved) = (String::new(), String::new());
    // Comments and blank lines go with the statement under them.
    let mut from = after_line(block.start);
    let mut last_moved = false;
    for (statement, ours) in inside.iter().zip(own(config, &inside)) {
        let text = &config[from..statement.end];
        if ours {
            kept.push_str(text);
        } else {
            moved.push_str(text);
        }
        last_moved = !ours;
        from = statement.end;
    }
    if moved.is_empty() {
        return Ok(config.to_string());
    }
    // Keys under the end marker belong to the last table above it: a moved one
    // goes back in front of them, and one of Bram's keeps them.
    let mut at = after_line(block.end);
    if !last_moved {
        after.truncate(after.iter().position(|s| s.header).unwrap_or(after.len()));
        at = after.last().map_or(at, |s| s.end);
    }
    let mut out = config[..after_line(block.start)].to_string();
    out.push_str(&kept);
    out.push_str(&config[from..at]);
    if !out.ends_with('\n') {
        out.push_str(if config.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        });
    }
    out.push_str(&moved);
    out.push_str(&config[at..]);
    Ok(out)
}

// Bram's tables in its hook block: its own hook groups, told by their command
// running from ~/.bram, and Codex's trust records, which stay with them.
fn codex_own_hook_statements(config: &str, inside: &[TomlStatement]) -> Vec<bool> {
    // Each statement's table, as the index of its header.
    let mut header = None;
    let tables: Vec<Option<usize>> = (0..inside.len())
        .map(|i| {
            if inside[i].header {
                header = Some(i);
            }
            header
        })
        .collect();
    let mut own = vec![false; inside.len()];
    let mut group: Option<(usize, &str)> = None;
    for (i, statement) in inside.iter().enumerate() {
        let path: Vec<&str> = statement.path.iter().map(String::as_str).collect();
        match (statement.header, tables[i], path.as_slice()) {
            (true, _, ["hooks", "state", ..]) => own[i] = true,
            (true, _, ["hooks", _]) => group = Some((i, &statement.path[1])),
            (true, _, ["hooks", event, "hooks"]) => {
                let runs_bram = (i + 1..inside.len())
                    .take_while(|&k| tables[k] == Some(i))
                    .any(|k| {
                        let line = &config[inside[k].start..inside[k].end];
                        inside[k]
                            .path
                            .first()
                            .is_some_and(|key| key.starts_with("command"))
                            && (line.contains(".bram") || line.contains("bram-guard"))
                    });
                own[i] = runs_bram;
                if let Some((g, name)) = group {
                    own[g] |= runs_bram && name == *event;
                }
            }
            _ => {}
        }
    }
    // A key has its table's answer; one above the first header stays.
    (0..inside.len())
        .map(|i| tables[i].map_or(true, |t| own[t]))
        .collect()
}

fn codex_hook_additions_moved_out(config: &str) -> Result<String, String> {
    codex_additions_moved_out(
        config,
        ENHANCE_CODEX_TOML_MARKER_START,
        ENHANCE_CODEX_TOML_MARKER_END,
        codex_own_hook_statements,
    )
}

// Bram's instructions block holds one key; anything else there is Codex's.
fn codex_instr_additions_moved_out(config: &str) -> Result<String, String> {
    codex_additions_moved_out(
        config,
        ENHANCE_CODEX_INSTR_MARKER_START,
        ENHANCE_CODEX_INSTR_MARKER_END,
        |_, inside| {
            inside
                .iter()
                .map(|s| !s.header && s.path == ["developer_instructions"])
                .collect()
        },
    )
}

// Bram's markers are comments, so a `#` inside one of the user's strings is
// hidden (same length, so ranges still fit) before looking for them.
fn toml_block_range(
    content: &str,
    start: &str,
    end: &str,
) -> Result<Option<std::ops::Range<usize>>, String> {
    use toml_parser::lexer::TokenKind as Kind;
    let mut seen = content.as_bytes().to_vec();
    for token in toml_parser::Source::new(content).lex() {
        if matches!(
            token.kind(),
            Kind::BasicString | Kind::LiteralString | Kind::MlBasicString | Kind::MlLiteralString
        ) {
            for byte in &mut seen[token.span().start()..token.span().end()] {
                if *byte == b'#' {
                    *byte = b'_';
                }
            }
        }
    }
    let seen = String::from_utf8_lossy(&seen);
    managed_block_range(&seen, start, end).map_err(|_| {
        format!("a line `{start}` has no `{end}` line after it; left untouched. Put that line back at the end of Bram's block, then run Setup again")
    })
}

// Removes the block with its line ending. At the top of the file the blank
// line Setup put under it goes too, which leaves the user's bytes as they were.
fn strip_marker_block(content: &str, start: &str, end: &str) -> Result<String, String> {
    let mut result = content.to_string();
    while let Some(range) = toml_block_range(&result, start, end)? {
        let head = result[..range.start]
            .trim_start_matches('\u{feff}')
            .is_empty();
        let mut cut_to = range.end;
        for _ in 0..if head { 2 } else { 1 } {
            let rest = &result[cut_to..];
            cut_to += ["\r\n", "\n"]
                .iter()
                .find(|eol| rest.starts_with(*eol))
                .map_or(0, |eol| eol.len());
        }
        result.replace_range(range.start..cut_to, "");
    }
    Ok(result)
}

#[cfg(test)]
mod codex_config_install_tests {
    use super::*;

    const MINE: &str = "model = \"gpt\"\n\n[mcp_servers.fs]\ncommand = \"fs\"\n";

    fn install(path: &Path) -> (Vec<String>, Vec<String>) {
        let (mut wrote, mut skipped) = (Vec::new(), Vec::new());
        let link = Path::new("/Users/x/.bram/bram-guard");
        install_codex_config(path, Some(link), &mut wrote, &mut skipped).unwrap();
        (wrote, skipped)
    }

    #[test]
    fn a_config_that_cannot_be_merged_is_left_alone() {
        let path = test_scratch("codex-config-damaged").join(".codex/config.toml");
        install(&path);
        let bram_only = std::fs::read_to_string(&path).unwrap();
        let full = format!("{bram_only}\n{MINE}");
        let mut cases = vec![[MINE.as_bytes(), b"# caf\xe9\n"].concat()];
        for end in [
            ENHANCE_CODEX_TOML_MARKER_END,
            ENHANCE_CODEX_INSTR_MARKER_END,
        ] {
            assert!(full.contains(end));
            cases.push(full.replace(&format!("{end}\n"), "").into_bytes());
        }
        for bytes in cases {
            std::fs::write(&path, &bytes).unwrap();
            let (wrote, skipped) = install(&path);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
            assert!(wrote.is_empty());
            assert!(
                skipped.len() == 1 && skipped[0].contains("left untouched"),
                "{skipped:?}"
            );
        }
    }

    #[test]
    fn a_users_config_keeps_its_text_and_a_second_run_writes_nothing() {
        let path = test_scratch("codex-config-ok").join(".codex/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, MINE).unwrap();
        assert_eq!(install(&path).0.len(), 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(MINE.trim_end()));
        assert!(codex_hook_block_current(
            &path,
            Some(Path::new("/Users/x/.bram/bram-guard"))
        ));
        assert!(codex_instr_block_current(&path));
        assert!(install(&path).0.is_empty());
    }

    // Runs Setup twice on `text`: the second run changes nothing.
    fn set_up(name: &str, text: &str) -> (String, Vec<String>) {
        let path = test_scratch(name).join(".codex/config.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let (_, skipped) = install(&path);
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(install(&path).0.is_empty(), "second run wrote: {after:?}");
        (after, skipped)
    }

    fn own_notices(skipped: &[String]) -> usize {
        skipped
            .iter()
            .filter(|s| s.contains("you set developer_instructions yourself"))
            .count()
    }

    #[test]
    fn a_users_developer_instructions_are_never_doubled() {
        for (i, text) in [
            "developer_instructions = \"mine\"\nmodel = \"gpt\"\n",
            "model = \"gpt\"\ndeveloper_instructions = \"mine\"\n\n[mcp_servers.fs]\ncommand = \"fs\"\n",
            "\"developer_instructions\" = \"mine\"\n",
            "'developer_instructions' = 'mine'\r\nmodel = \"gpt\"\r\n",
            "\u{feff}developer_instructions = \"mine\"\n",
            "developer_instructions = \"\"\"\n# bram-instructions:start\ndeveloper_instructions = \"x\"\n# bram-instructions:end\n# bram:start\n\"\"\"\n",
            // Under comments that aren't Bram's markers, as in a block an
            // earlier app wrote: the text is the user's.
            "# old-instructions:start\ndeveloper_instructions = \"old\"\n# old-instructions:end\n\n[mcp_servers.fs]\ncommand = \"fs\"\n",
        ]
        .into_iter()
        .enumerate()
        {
            let (after, skipped) = set_up(&format!("codex-own-{i}"), text);
            assert!(after.starts_with(text), "{after:?}");
            assert!(!after[text.len()..].contains("developer_instructions"));
            assert!(toml::from_str::<toml::Table>(&after).is_ok(), "{after:?}");
            assert_eq!(own_notices(&skipped), 1, "{skipped:?}");
            let root = Path::new("/nowhere");
            assert_eq!(setup_notices(&skipped, root).len(), 1, "{skipped:?}");
        }
    }

    #[test]
    fn the_same_name_that_is_not_the_setting_still_gets_brams_block() {
        for (i, text) in [
            "[profiles.x]\ndeveloper_instructions = \"mine\"\n",
            "model = \"\"\"\ndeveloper_instructions = \"x\"\n# bram-instructions:start\n# bram-instructions:end\n\"\"\"\n",
            "# developer_instructions = \"off\"\n",
            "\u{feff}model = \"gpt\"\r\n",
        ]
        .into_iter()
        .enumerate()
        {
            let (after, skipped) = set_up(&format!("codex-not-own-{i}"), text);
            assert!(after.contains(text.trim_start_matches('\u{feff}').trim_end()));
            assert!(after.trim_start_matches('\u{feff}').starts_with(ENHANCE_CODEX_INSTR_MARKER_START));
            assert!(toml::from_str::<toml::Table>(&after).is_ok(), "{after:?}");
            assert_eq!(own_notices(&skipped), 0, "{skipped:?}");
        }
    }

    #[test]
    fn a_config_an_earlier_setup_broke_is_repaired() {
        let block = format!(
            "{ENHANCE_CODEX_INSTR_MARKER_START}\ndeveloper_instructions = {}\n{ENHANCE_CODEX_INSTR_MARKER_END}",
            toml_basic_string(ENHANCE_CODEX_GATE_PROSE)
        );
        for (i, theirs) in [
            "developer_instructions = \"mine\"\n\n[a]\nb = 1\n",
            "model = \"gpt\"\r\ndeveloper_instructions = \"mine\"\r\n",
        ]
        .into_iter()
        .enumerate()
        {
            // As the old Setup left it: its hook block after, its
            // instructions above.
            let link = Path::new("/Users/x/.bram/bram-guard");
            let hooks = codex_hook_toml_block(Some(link)).unwrap();
            let rest = format!("{}\n\n{hooks}\n", theirs.trim_end());
            let broken = format!("{block}\n\n{rest}");
            assert!(toml::from_str::<toml::Table>(&broken).is_err());
            let (after, _) = set_up(&format!("codex-repair-{i}"), &broken);
            assert_eq!(after, rest);
            assert!(toml::from_str::<toml::Table>(&after).is_ok(), "{after:?}");
        }
    }

    #[test]
    fn a_config_that_is_not_valid_toml_is_never_written() {
        for (i, text) in [
            "model = \"gpt\n",
            "developer_instructions = \"mine\"\n[a\n",
            "model = \"a\"\nmodel = \"b\"\n",
        ]
        .into_iter()
        .enumerate()
        {
            let (after, skipped) = set_up(&format!("codex-invalid-{i}"), text);
            assert_eq!(after, text);
            assert_eq!(skipped.len(), 1, "{skipped:?}");
            assert!(skipped[0].contains("not valid TOML, line "), "{skipped:?}");
            assert!(skipped[0].contains(SETUP_AGAIN));
        }
    }

    #[test]
    fn what_codex_adds_inside_brams_blocks_is_kept() {
        let link = Path::new("/Users/x/.bram/bram-guard");
        let hooks = codex_hook_toml_block(Some(link)).unwrap();
        let (fresh, _) = set_up("codex-adds-fresh", "");
        // As Codex 0.180.0 writes them: a top-level key after the last one,
        // tables after the last table, so each is above an end marker.
        let key = "model = \"gpt-x\"\n";
        let tables = concat!(
            "\n[mcp_servers.demo]\ncommand = \"echo\"\nargs = [\n  \"hi\",\n]\n",
            "\n[mcp_servers.demo.env]\nA = \"1\"\n",
            "\n[projects.\"/tmp/a ] b\"]\ntrust_level = \"trusted\"\n",
            "\n[projects.\"C:\\\\Users\\\\me\\\\app\"]\ntrust_level = \"trusted\"\n",
            "\n[projects.'C:\\Users\\me\\[two]']\ntrust_level = \"trusted\"\n",
            "\n# mine\n[tui]\nnote = \"\"\"\n[not.a.table]\n# bram:end\n\"\"\"\n",
            "\n[[profiles_list]]\nn = 1\n\n[[profiles_list]]\nn = 2\n",
            "\n[[hooks.PreToolUse]]\nmatcher = \"Bash\"\n",
            "\n[[hooks.PreToolUse.hooks]]\ntype = \"command\"\ncommand = \"mine\"\n",
        );
        let state = "\n[hooks.state.\"/Users/x/.codex/config.toml:pre_tool_use:0:0\"]\ntrusted_hash = \"sha256:x\"\n";
        for (i, eol) in ["\n", "\r\n"].into_iter().enumerate() {
            let crlf = |t: &str| t.replace('\n', eol);
            let added = fresh
                .replace(
                    ENHANCE_CODEX_INSTR_MARKER_END,
                    &format!("{key}{ENHANCE_CODEX_INSTR_MARKER_END}"),
                )
                .replace(
                    ENHANCE_CODEX_TOML_MARKER_END,
                    &format!("{tables}{state}{ENHANCE_CODEX_TOML_MARKER_END}"),
                );
            let path = test_scratch(&format!("codex-adds-current-{i}")).join("config.toml");
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, crlf(&added)).unwrap();
            assert!(codex_hook_block_current(&path, Some(link)));
            assert!(codex_instr_block_current(&path));

            let (after, _) = set_up(&format!("codex-adds-{i}"), &crlf(&added));
            toml::from_str::<toml::Table>(&after).expect("valid TOML");
            // Moved, text and order as they were, below each end marker.
            let below = format!("{ENHANCE_CODEX_INSTR_MARKER_END}{eol}{}", crlf(key));
            assert!(after.contains(&below), "{after:?}");
            let below = format!("{ENHANCE_CODEX_TOML_MARKER_END}{eol}{}", crlf(tables));
            assert!(after.ends_with(&below), "{after:?}");
            let block = toml_block_range(
                &after,
                ENHANCE_CODEX_TOML_MARKER_START,
                ENHANCE_CODEX_TOML_MARKER_END,
            )
            .unwrap()
            .unwrap();
            assert!(after[block].contains("sha256:x"), "{after:?}");
            assert_eq!(after.matches("[tui]").count(), 1);
            assert!(codex_hook_block_current(&path, Some(link)));

            // Codex adds again: above `# bram:end`, as before.
            let more = crlf("\n[features]\nx = true\n");
            // The first is the block's end; the moved string holds another.
            let again = after.replacen(
                ENHANCE_CODEX_TOML_MARKER_END,
                &format!("{more}{ENHANCE_CODEX_TOML_MARKER_END}"),
                1,
            );
            let (twice, _) = set_up(&format!("codex-adds-again-{i}"), &again);
            let parsed = toml::from_str::<toml::Table>(&twice).expect("valid TOML");
            assert_eq!(parsed["features"]["x"].as_bool(), Some(true));
            assert_eq!(
                parsed["mcp_servers"]["demo"]["env"]["A"].as_str(),
                Some("1")
            );
        }
        // No link: the block goes, and what Codex added stays.
        let with = hooks.replace(
            ENHANCE_CODEX_TOML_MARKER_END,
            &format!("{tables}{ENHANCE_CODEX_TOML_MARKER_END}"),
        );
        let without = codex_config_with_hooks(&with, Path::new("/x"), None).unwrap();
        assert!(without.contains(tables.trim_start()), "{without:?}");
        assert!(
            toml::from_str::<toml::Table>(&without).is_ok(),
            "{without:?}"
        );
        assert!(!without.contains("bram-guard"), "{without:?}");
    }

    #[test]
    fn keys_under_the_end_marker_stay_with_their_table() {
        let (fresh, _) = set_up("codex-tail-fresh", "");
        let text = fresh.replace(
            ENHANCE_CODEX_TOML_MARKER_END,
            &format!("\n[tui]\n{ENHANCE_CODEX_TOML_MARKER_END}\nanimations = false"),
        );
        let (after, _) = set_up("codex-tail", &text);
        let parsed = toml::from_str::<toml::Table>(&after).expect("valid TOML");
        assert_eq!(parsed["tui"]["animations"].as_bool(), Some(false));
        // Under a table of Bram's they stay where they are.
        let text = fresh.replace(
            ENHANCE_CODEX_TOML_MARKER_END,
            &format!("\n[tui]\n\n[hooks.state.\"k\"]\n{ENHANCE_CODEX_TOML_MARKER_END}\ntrusted_hash = \"x\""),
        );
        let (after, _) = set_up("codex-tail-own", &text);
        let parsed = toml::from_str::<toml::Table>(&after).expect("valid TOML");
        assert_eq!(
            parsed["hooks"]["state"]["k"]["trusted_hash"].as_str(),
            Some("x")
        );
    }

    #[test]
    fn a_table_both_inside_and_outside_the_block_is_left_alone() {
        let (fresh, _) = set_up("codex-twice-fresh", "");
        let text = format!(
            "{}\n[tui]\na = 2\n",
            fresh.replace(
                ENHANCE_CODEX_TOML_MARKER_END,
                &format!("[tui]\na = 1\n{ENHANCE_CODEX_TOML_MARKER_END}"),
            )
        );
        let (after, skipped) = set_up("codex-twice", &text);
        assert_eq!(after, text);
        assert!(skipped[0].contains("not valid TOML"), "{skipped:?}");
    }

    #[test]
    fn switching_a_hook_back_on_keeps_crlf() {
        let config = Path::new("/Users/x/.codex/config.toml");
        let block = codex_hook_toml_block(Some(Path::new("/Users/x/.bram/bram-guard"))).unwrap();
        let text = format!(
            "{block}\n[hooks.state.\"/Users/x/.codex/config.toml:pre_tool_use:0:0\"]\nenabled = false\nx = 1\n"
        )
        .replace('\n', "\r\n");
        assert_eq!(
            strip_disabled_bram_hook_flags(&text, config),
            text.replace("enabled = false\r\n", "")
        );
    }
}

// Quote a string as a TOML basic string literal — wraps in double quotes and
// escapes backslashes / double quotes / control chars per TOML spec.
fn toml_basic_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

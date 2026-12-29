//! Readers for Codex's `exec` scripts and `apply_patch` envelopes.

use crate::shell_text::unwrap_codex_shell_command;
use serde::Deserialize;

// Added for the library switch that follows; the import keeps it declared as used.
use tree_sitter_javascript as _;

pub(crate) fn st_codex_exec_nested_mcp_name(script: &str) -> Option<String> {
    let marker = "tools.mcp__";
    let mut names = Vec::new();
    for (start, _) in script.match_indices(marker) {
        let name_start = start + "tools.".len();
        let rest = script.get(name_start..)?;
        let len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        let name = rest.get(..len)?;
        if !name.is_empty() {
            names.push(name.to_string());
        }
    }
    if names.len() == 1 {
        names.pop()
    } else {
        None
    }
}

pub(crate) fn st_codex_exec_string_field(script: &str, key: &str) -> Option<String> {
    let marker = format!("{}:", key);
    let mut offset = 0usize;
    while let Some(found) = script.get(offset..)?.find(&marker) {
        let mut index = offset + found + marker.len();
        while script
            .as_bytes()
            .get(index)
            .is_some_and(u8::is_ascii_whitespace)
        {
            index += 1;
        }
        let quote = *script.as_bytes().get(index)?;
        if quote != b'"' && quote != b'\'' {
            offset = index;
            continue;
        }
        index += 1;
        let mut value = String::new();
        let mut escaped = false;
        for character in script.get(index..)?.chars() {
            if escaped {
                value.push(match character {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == quote as char {
                return Some(value);
            } else {
                value.push(character);
            }
        }
        return None;
    }
    None
}

fn st_codex_js_string_at(script: &str, start: usize) -> Option<(String, usize)> {
    let bytes = script.as_bytes();
    let quote = *bytes.get(start)?;
    if quote != b'"' && quote != b'\'' && quote != b'`' {
        return None;
    }
    let mut value = String::new();
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == quote {
            return Some((value, index + 1));
        }
        if bytes[index] == b'\\' {
            index += 1;
            let escaped = *bytes.get(index)?;
            match escaped {
                b'n' => value.push('\n'),
                b'r' => value.push('\r'),
                b't' => value.push('\t'),
                b'b' => value.push('\u{0008}'),
                b'f' => value.push('\u{000C}'),
                b'u' => {
                    let unit = |at: usize| u16::from_str_radix(script.get(at..at + 4)?, 16).ok();
                    let first = unit(index + 1)?;
                    index += 4;
                    // An emoji is two escapes, a surrogate pair.
                    let second = script
                        .get(index + 1..index + 3)
                        .filter(|next| *next == "\\u" && (0xD800..0xDC00).contains(&first))
                        .and_then(|_| unit(index + 3));
                    if second.is_some() {
                        index += 6;
                    }
                    let units = [Some(first), second].into_iter().flatten();
                    value.extend(
                        char::decode_utf16(units).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)),
                    );
                }
                other => value.push(other as char),
            }
            index += 1;
            continue;
        }
        let character = script.get(index..)?.chars().next()?;
        value.push(character);
        index += character.len_utf8();
    }
    None
}

fn st_codex_js_comment_at(bytes: &[u8], index: usize) -> bool {
    matches!(bytes.get(index + 1), Some(b'/' | b'*'))
}

// The index after the `//` or `/* */` comment at `start` (a line comment ends
// before its newline); None for a block comment that never closes.
fn st_codex_js_comment_end(bytes: &[u8], start: usize) -> Option<usize> {
    let body = bytes.get(start + 2..)?;
    if bytes[start + 1] == b'/' {
        let len = body.iter().position(|b| *b == b'\n');
        return Some(len.map_or(bytes.len(), |n| start + 2 + n));
    }
    let len = body.windows(2).position(|pair| pair == b"*/")?;
    Some(start + 2 + len + 2)
}

fn st_codex_js_object_end(script: &str, start: usize) -> Option<usize> {
    let bytes = script.as_bytes();
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let mut closers = Vec::new();
    let mut index = start;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' | b'`' => {
                index = st_codex_js_string_at(script, index)?.1;
                continue;
            }
            b'/' if st_codex_js_comment_at(bytes, index) => {
                index = st_codex_js_comment_end(bytes, index)?;
                continue;
            }
            b'{' => closers.push(b'}'),
            b'[' => closers.push(b']'),
            b'(' => closers.push(b')'),
            b'}' | b']' | b')' => {
                if closers.pop() != Some(bytes[index]) {
                    return None;
                }
                if closers.is_empty() {
                    return Some(index + 1);
                }
            }
            _ => {}
        }
        index += 1;
    }
    None
}

// What follows an object key ending at `index`: None when no colon does, else
// the string literal after it (None inside for a template or anything else).
fn st_codex_js_value_after_key(object: &str, index: usize) -> Option<Option<String>> {
    let bytes = object.as_bytes();
    let skip_spaces = |mut at: usize| {
        while bytes.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        at
    };
    let colon = skip_spaces(index);
    if bytes.get(colon) != Some(&b':') {
        return None;
    }
    let value_start = skip_spaces(colon + 1);
    if bytes.get(value_start) == Some(&b'`') {
        return Some(None);
    }
    Some(st_codex_js_string_at(object, value_start).map(|(value, _)| value))
}

fn st_codex_js_object_string_field(object: &str, key: &str) -> Option<String> {
    let bytes = object.as_bytes();
    if bytes.first() != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' | b'`' => {
                let (candidate, end) = st_codex_js_string_at(object, index)?;
                if depth == 1 && candidate == key {
                    if let Some(value) = st_codex_js_value_after_key(object, end) {
                        return value;
                    }
                }
                index = end;
                continue;
            }
            b'/' if st_codex_js_comment_at(bytes, index) => {
                index = st_codex_js_comment_end(bytes, index)?;
                continue;
            }
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => depth = depth.checked_sub(1)?,
            byte if depth == 1 && (byte.is_ascii_alphabetic() || byte == b'_') => {
                let start = index;
                index += 1;
                while bytes
                    .get(index)
                    .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                {
                    index += 1;
                }
                if object.get(start..index)? == key {
                    if let Some(value) = st_codex_js_value_after_key(object, index) {
                        return value;
                    }
                }
                continue;
            }
            _ => {}
        }
        index += 1;
    }
    None
}

// Codex "unified exec" (custom_tool_call, name="exec", CLI upgrade — NOT
// model-specific): `input` is a JS orchestration script that calls either
// `tools.exec_command({cmd:"..."})` or `tools.shell_command({command:"..."})`.
// Read only literal fields from those call objects; dynamic or malformed
// shapes return no commands so callers retain the raw-script fallback.
pub(crate) fn st_codex_exec_cmds(input: &str) -> Vec<String> {
    const CALLS: [(&str, &str, bool); 2] = [
        ("tools.exec_command", "cmd", false),
        ("tools.shell_command", "command", true),
    ];
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' | b'`' => {
                let Some((_, end)) = st_codex_js_string_at(input, index) else {
                    return Vec::new();
                };
                index = end;
                continue;
            }
            b'/' if st_codex_js_comment_at(bytes, index) => {
                let Some(end) = st_codex_js_comment_end(bytes, index) else {
                    return Vec::new();
                };
                index = end;
                continue;
            }
            _ => {}
        }

        let matched = CALLS.iter().find(|(marker, _, _)| {
            bytes[index..].starts_with(marker.as_bytes())
                && bytes
                    .get(index + marker.len())
                    .map(|byte| !byte.is_ascii_alphanumeric() && *byte != b'_')
                    .unwrap_or(true)
        });
        let Some((marker, field, unwrap_shell)) = matched else {
            index += 1;
            continue;
        };
        let mut object_start = index + marker.len();
        while bytes.get(object_start).is_some_and(u8::is_ascii_whitespace) {
            object_start += 1;
        }
        if bytes.get(object_start) != Some(&b'(') {
            index += marker.len();
            continue;
        }
        object_start += 1;
        while bytes.get(object_start).is_some_and(u8::is_ascii_whitespace) {
            object_start += 1;
        }
        let Some(object_end) = st_codex_js_object_end(input, object_start) else {
            return Vec::new();
        };
        let object = input.get(object_start..object_end).unwrap_or_default();
        if let Some(command) = st_codex_js_object_string_field(object, field) {
            let command = if *unwrap_shell {
                unwrap_codex_shell_command(&command).unwrap_or(command)
            } else {
                command
            };
            out.push(command);
        }
        index = object_end;
    }
    out
}

// codex-exec-wrapped-apply-patch-diff: Codex unified-exec expresses an
// apply_patch as a JS script that assigns a "*** Begin Patch…" string literal
// (any of the three quotes; a `${…}` in a template stays as written)
// and calls tools.apply_patch(...). Extract and JS-unescape that patch literal
// so the existing apply_patch rendering path can show a diff. Returns None for
// any exec script that isn't an apply_patch wrapper (real shell exec, or a
// patch shape we don't recognize) — the caller keeps its current behavior.
pub(crate) fn exec_wrapped_apply_patch(script: &str) -> Option<String> {
    if !script.contains("tools.apply_patch(") {
        return None;
    }
    let bytes = script.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            quote @ (b'"' | b'\'' | b'`') => {
                let (decoded, end) = st_codex_js_string_at(script, index)?;
                let patch = if script[..index].ends_with("String.raw") {
                    script[index + 1..end - 1].to_string()
                } else {
                    decoded
                };
                // A template can hold a nested one, which ends the literal
                // early: take a patch from it only when it is whole.
                if patch.trim_start().starts_with("*** Begin Patch")
                    && (quote != b'`' || patch.trim_end().ends_with("*** End Patch"))
                {
                    return Some(patch);
                }
                index = end;
            }
            b'/' if st_codex_js_comment_at(bytes, index) => {
                index = st_codex_js_comment_end(bytes, index)?;
            }
            _ => index += 1,
        }
    }
    None
}

#[derive(Debug, Default, Deserialize)]
struct ShellArgs {
    #[serde(default)]
    cmd: Option<String>,
    #[serde(default)]
    command: Option<ShellCommand>,
    #[serde(default)]
    workdir: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ShellCommand {
    One(String),
    Argv(Vec<String>),
}

/// The command lines of one Codex shell call and its `workdir`. The call is
/// JSON arguments (`{"cmd": ...}`, `{"command": ["bash","-lc",...]}`), or the
/// JavaScript of an `exec` call that runs `tools.exec_command({cmd: "..."})`
/// one or several times; anything else is taken as the command itself.
pub fn shell_call(raw: &str) -> (Vec<String>, Option<String>) {
    if let Ok(a) = serde_json::from_str::<ShellArgs>(raw) {
        let cmd = match (a.cmd, a.command) {
            (Some(c), _) => Some(c),
            (None, Some(ShellCommand::One(c))) => Some(c),
            (None, Some(ShellCommand::Argv(v))) => match v.first().map(String::as_str) {
                Some("bash") | Some("sh") | Some("zsh") if v.len() >= 3 => v.last().cloned(),
                _ => Some(v.join(" ")),
            },
            _ => None,
        };
        if let Some(c) = cmd {
            return (vec![c], a.workdir);
        }
    }
    let mut cmds = Vec::new();
    let mut rest = raw;
    while let Some(i) = rest.find("cmd:") {
        rest = &rest[i + 4..];
        let t = rest.trim_start();
        let Some(q) = t.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else {
            continue;
        };
        let mut lit = String::new();
        let mut chars = t[1..].chars();
        let mut used = 1;
        while let Some(c) = chars.next() {
            used += c.len_utf8();
            match c {
                '\\' => match chars.next() {
                    Some('n') => {
                        used += 1;
                        lit.push('\n');
                    }
                    Some(e) => {
                        used += e.len_utf8();
                        lit.push(e);
                    }
                    None => break,
                },
                c if c == q => break,
                c => lit.push(c),
            }
        }
        rest = &t[used.min(t.len())..];
        cmds.push(lit);
    }
    if cmds.is_empty() {
        cmds.push(raw.to_string());
    }
    (cmds, None)
}

pub(crate) fn diff_patch_paths(patch: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in patch.lines() {
        let candidate = line
            .strip_prefix("*** Update File: ")
            .or_else(|| line.strip_prefix("*** Add File: "))
            .or_else(|| line.strip_prefix("*** Delete File: "))
            .or_else(|| line.strip_prefix("--- a/"))
            .or_else(|| line.strip_prefix("+++ b/"));
        if let Some(path) = candidate {
            let p = path.trim();
            if !p.is_empty() && p != "/dev/null" && !paths.iter().any(|seen| seen == p) {
                paths.push(p.to_string());
            }
        }
    }
    paths
}

/// The Codex `apply_patch` file lines in `text`, raw or quoted inside an
/// `exec` script (where the patch's newlines are the two characters `\n`).
pub fn patch_paths(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for marker in ["*** Update File: ", "*** Add File: ", "*** Delete File: "] {
        let mut rest = text;
        while let Some(i) = rest.find(marker) {
            rest = &rest[i + marker.len()..];
            let end = rest
                .find("\\n")
                .into_iter()
                .chain(rest.find('\n'))
                .chain(rest.find('"'))
                .min()
                .unwrap_or(rest.len());
            let path = rest[..end].trim();
            if !path.is_empty() && !out.iter().any(|p| p == path) {
                out.push(path.to_string());
            }
            rest = &rest[end..];
        }
    }
    out
}

// "<first file> patch", from an apply_patch body.
pub(crate) fn st_patch_summary(patch: &str) -> String {
    let headers = ["*** Add File: ", "*** Update File: ", "*** Delete File: "];
    patch
        .lines()
        .find_map(|line| headers.iter().find_map(|h| line.strip_prefix(h)))
        .map_or_else(|| "patch".to_string(), |path| format!("{} patch", path))
}

// Normalize a Codex apply_patch envelope into a standard unified diff so
// DiffView (via /__diff/annotate) renders it git-style — file headers plus
// red/green hunks — instead of the raw `*** Begin Patch / *** Add File: /
// @@` scaffolding (apply-patch-diffview-render iterate: "improve the
// format"). Drops the Begin/End wrapper and maps the file markers to
// ---/+++ headers; every other line (@@, +, -, context) passes through
// unchanged. Input without the envelope is returned as-is.
pub(crate) fn st_apply_patch_to_unified_diff(patch: &str) -> String {
    if !patch.contains("*** Begin Patch") {
        return patch.to_string();
    }
    let mut out: Vec<String> = Vec::new();
    for line in patch.lines() {
        if line == "*** Begin Patch" || line == "*** End Patch" {
            continue;
        }
        if let Some(p) = line.strip_prefix("*** Add File: ") {
            out.push("--- /dev/null".to_string());
            out.push(format!("+++ b/{}", p));
        } else if let Some(p) = line.strip_prefix("*** Update File: ") {
            out.push(format!("--- a/{}", p));
            out.push(format!("+++ b/{}", p));
        } else if let Some(p) = line.strip_prefix("*** Delete File: ") {
            out.push(format!("--- a/{}", p));
            out.push("+++ /dev/null".to_string());
        } else {
            out.push(line.to_string());
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod apply_patch_diff_tests {
    use super::st_apply_patch_to_unified_diff;

    #[test]
    fn add_file_becomes_dev_null_header() {
        let patch = "*** Begin Patch\n*** Add File: resources/x.json\n+{\"a\":1}\n*** End Patch";
        assert_eq!(
            st_apply_patch_to_unified_diff(patch),
            "--- /dev/null\n+++ b/resources/x.json\n+{\"a\":1}"
        );
    }

    #[test]
    fn update_and_delete_map_to_ab_headers() {
        let upd = "*** Begin Patch\n*** Update File: src/f.rs\n@@\n-old\n+new\n*** End Patch";
        assert_eq!(
            st_apply_patch_to_unified_diff(upd),
            "--- a/src/f.rs\n+++ b/src/f.rs\n@@\n-old\n+new"
        );
        let del = "*** Begin Patch\n*** Delete File: src/gone.rs\n*** End Patch";
        assert_eq!(
            st_apply_patch_to_unified_diff(del),
            "--- a/src/gone.rs\n+++ /dev/null"
        );
    }

    #[test]
    fn non_envelope_input_is_unchanged() {
        let plain = "--- a/f\n+++ b/f\n@@ -1 +1 @@\n-a\n+b";
        assert_eq!(st_apply_patch_to_unified_diff(plain), plain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::st_codex_tool_name;

    fn exec_call(input: &str) -> serde_json::Value {
        serde_json::json!({ "type": "custom_tool_call", "name": "exec", "input": input })
    }

    // Shapes from Codex sessions of December 2026.
    #[test]
    fn a_patch_in_a_template_or_single_quotes_renders_as_diff() {
        use crate::exec_wrapped_apply_patch;
        let patch = "*** Begin Patch\n*** Update File: app/a.js\n@@\n-old\n+it's `new` \u{1F600}\n*** End Patch";
        for script in [
            "// don't stop here\nconst patch = `*** Begin Patch\n*** Update File: app/a.js\n@@\n-old\n+it's \\`new\\` \u{1F600}\n*** End Patch\n`;\ntext(await tools.apply_patch(patch));",
            "text(await tools.apply_patch('*** Begin Patch\\n*** Update File: app/a.js\\n@@\\n-old\\n+it\\'s `new` \\uD83D\\uDE00\\n*** End Patch'));",
        ] {
            assert_eq!(
                exec_wrapped_apply_patch(script).as_deref().map(str::trim),
                Some(patch)
            );
            assert_eq!(st_codex_tool_name(&exec_call(script)), "apply_patch");
        }
        // A nested template cuts the literal short: no diff of half a patch.
        assert_eq!(
            exec_wrapped_apply_patch(
                "tools.apply_patch(`*** Begin Patch\n+${a ? `x` : ''}\n*** End Patch`)"
            ),
            None
        );
        // String.raw keeps its backslashes.
        assert_eq!(
            exec_wrapped_apply_patch(
                "tools.apply_patch(String.raw`*** Begin Patch\n+a\\nb\n*** End Patch`)"
            )
            .as_deref(),
            Some("*** Begin Patch\n+a\\nb\n*** End Patch")
        );
    }

    #[test]
    fn extracts_embedded_shell_commands_quote_aware() {
        let script = r#"const rs = await Promise.all([
  tools.exec_command({cmd:"git status --short", "workdir":"/x"}),
  tools.exec_command({cmd:"rg -n \"GPT-5\\.5\" app", "workdir":"/x"}),
]);"#;
        let cmds = st_codex_exec_cmds(script);
        assert_eq!(cmds.len(), 2);
        assert_eq!(cmds[0], "git status --short");
        assert_eq!(cmds[1], "rg -n \"GPT-5\\.5\" app");
    }

    #[test]
    fn a_codex_exec_call_with_several_commands_names_each_of_them() {
        let raw = r#"const rs=await Promise.allSettled([
tools.exec_command({cmd:"sed -n '10,20p' src-tauri/src/lib.rs",max_output_tokens:9000}),
tools.exec_command({cmd:"git rev-parse HEAD; sed -n '50,60p' src-tauri/src/lib.rs",max_output_tokens:9000}),
]);"#;
        let (cmds, _) = shell_call(raw);
        assert_eq!(cmds.len(), 2);
        // A function_call's JSON arguments.
        let (cmds, wd) = shell_call(r#"{"cmd":"head -n 5 src-tauri/src/lib.rs","workdir":"/w"}"#);
        assert_eq!(cmds, vec!["head -n 5 src-tauri/src/lib.rs"]);
        assert_eq!(wd.as_deref(), Some("/w"));
        let (cmds, _) =
            shell_call(r#"{"command":["bash","-lc","tail -n 3 src-tauri/src/lib.rs"]}"#);
        assert_eq!(cmds, vec!["tail -n 3 src-tauri/src/lib.rs"]);
    }

    #[test]
    fn patch_paths_read_raw_and_exec_quoted_patches() {
        let raw = "*** Begin Patch\n*** Update File: /r/x.rs\n@@\n-a\n+b\n*** Add File: /r/new.md\n+hi\n*** End Patch";
        assert_eq!(patch_paths(raw), ["/r/x.rs", "/r/new.md"]);
        let quoted = r#"text(await tools.apply_patch("*** Begin Patch\n*** Delete File: docs/old.md\n*** End Patch"));"#;
        assert_eq!(patch_paths(quoted), ["docs/old.md"]);
        assert!(patch_paths("no patch here").is_empty());
    }
}

//! Readers for Codex's `exec` scripts and `apply_patch` envelopes.
//!
//! Codex only: the other providers don't wrap tool calls in JavaScript. A
//! script that doesn't parse reads as nothing, so callers show its raw text.

use crate::shell_text::unwrap_codex_shell_command;
use serde::Deserialize;
use std::cell::RefCell;
use tree_sitter::{Node, Parser, Tree};

// One Transcript row asks about its script several times over, and parsing is
// most of the cost, so the last tree is kept.
fn parse_script(script: &str) -> Option<Tree> {
    thread_local! {
        static LAST: RefCell<(String, Option<Tree>)> = RefCell::default();
    }
    LAST.with_borrow_mut(|(last, tree)| {
        if last != script {
            *tree = read_script(script);
            script.clone_into(last);
        }
        tree.clone()
    })
}

fn read_script(script: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser
        .set_language(&tree_sitter_javascript::LANGUAGE.into())
        .ok()?;
    let tree = parser.parse(script, None)?;
    (!tree.root_node().has_error()).then_some(tree)
}

/// `root` and everything under it, in script order.
fn nodes(root: Node) -> impl Iterator<Item = Node> {
    let mut cursor = root.walk();
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let node = cursor.node();
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    done = true;
                    break;
                }
            }
        }
        Some(node)
    })
}

fn text<'a>(node: Node, script: &'a str) -> &'a str {
    &script[node.byte_range()]
}

fn callee<'a>(node: Node, script: &'a str) -> Option<&'a str> {
    (node.kind() == "call_expression")
        .then(|| node.child_by_field_name("function"))?
        .map(|function| text(function, script))
}

/// The value of an object's `key: …` pair, when this node is that pair.
fn pair_value<'t>(node: Node<'t>, script: &str, key: &str) -> Option<Node<'t>> {
    if node.kind() != "pair" {
        return None;
    }
    let name = text(node.child_by_field_name("key")?, script);
    (name.trim_matches(['"', '\'']) == key).then(|| node.child_by_field_name("value"))?
}

// The grammar marks escapes but leaves decoding to us. UTF-16 units, so that
// the two halves of `\uD83D\uDE00` join.
fn push_escape(escape: &str, units: &mut Vec<u16>) {
    let body = &escape[1..];
    let code = match body.chars().next() {
        Some('n') => 0x0A,
        Some('r') => 0x0D,
        Some('t') => 0x09,
        Some('b') => 0x08,
        Some('f') => 0x0C,
        Some('v') => 0x0B,
        Some('0') if body.len() == 1 => 0,
        Some('x' | 'u') => {
            u32::from_str_radix(body[1..].trim_matches(['{', '}']), 16).unwrap_or(0xFFFD)
        }
        // A line continuation.
        Some('\r' | '\n' | '\u{2028}' | '\u{2029}') => return,
        _ => return units.extend(body.encode_utf16()),
    };
    match u16::try_from(code) {
        Ok(unit) => units.push(unit),
        Err(_) => {
            let c = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
            units.extend(c.encode_utf16(&mut [0; 2]).iter());
        }
    }
}

/// The string at `node` (quoted, in backticks or `String.raw`) and the node
/// that carries its quotes. A `${…}` stays as written.
fn string_literal<'t>(node: Node<'t>, script: &str) -> Option<(Node<'t>, String)> {
    let raw = callee(node, script) == Some("String.raw");
    let quoted = if raw {
        node.child_by_field_name("arguments")?
    } else {
        node
    };
    if !matches!(quoted.kind(), "string" | "template_string") {
        return None;
    }
    let (mut at, end) = (quoted.start_byte() + 1, quoted.end_byte() - 1);
    if raw {
        return Some((quoted, script[at..end].to_string()));
    }
    let mut units = Vec::new();
    let mut cursor = quoted.walk();
    for part in quoted.named_children(&mut cursor) {
        if part.kind() == "escape_sequence" {
            units.extend(script[at..part.start_byte()].encode_utf16());
            push_escape(text(part, script), &mut units);
            at = part.end_byte();
        }
    }
    units.extend(script[at..end].encode_utf16());
    Some((quoted, String::from_utf16_lossy(&units)))
}

/// A string whose whole value the script spells out: no `${…}`.
fn plain_string(node: Node, script: &str) -> Option<String> {
    let (quoted, value) = string_literal(node, script)?;
    let mut cursor = quoted.walk();
    let fixed = quoted
        .named_children(&mut cursor)
        .all(|part| part.kind() != "template_substitution");
    fixed.then_some(value)
}

pub(crate) fn st_codex_exec_nested_mcp_name(script: &str) -> Option<String> {
    if !script.contains("tools.mcp__") {
        return None;
    }
    let tree = parse_script(script)?;
    let mut names = nodes(tree.root_node()).filter_map(|node| {
        let object = node.child_by_field_name("object")?;
        let name = text(node.child_by_field_name("property")?, script);
        (text(object, script) == "tools" && name.starts_with("mcp__")).then_some(name)
    });
    let name = names.next()?;
    names.next().is_none().then(|| name.to_string())
}

pub(crate) fn st_codex_exec_string_field(script: &str, key: &str) -> Option<String> {
    let tree = parse_script(script)?;
    let found = nodes(tree.root_node())
        .find_map(|node| plain_string(pair_value(node, script, key)?, script));
    found
}

/// The value of `field` in the object literal a tool call is given.
fn shell_field<'t>(call: Node<'t>, script: &str, field: &str) -> Option<Node<'t>> {
    let arguments = call.child_by_field_name("arguments")?;
    let mut cursor = arguments.walk();
    let object = arguments
        .named_children(&mut cursor)
        .find(|n| n.kind() != "comment")
        .filter(|n| n.kind() == "object")?;
    let mut cursor = object.walk();
    let value = object
        .named_children(&mut cursor)
        .find_map(|pair| pair_value(pair, script, field));
    value
}

// Codex "unified exec" (custom_tool_call, name="exec", CLI upgrade — NOT
// model-specific): `input` is a JS orchestration script that calls either
// `tools.exec_command({cmd:"..."})` or `tools.shell_command({command:"..."})`.
// Only literal fields of those call objects are read; a dynamic or unreadable
// script gives no commands so callers keep the raw-script fallback.
pub(crate) fn st_codex_exec_cmds(input: &str) -> Vec<String> {
    if !input.contains("tools.") {
        return Vec::new();
    }
    let Some(tree) = parse_script(input) else {
        return Vec::new();
    };
    // Each shell call's command, None when the script works it out, and
    // whether it is written in backticks.
    let calls: Vec<(Option<String>, bool)> = nodes(tree.root_node())
        .filter_map(|node| {
            let (field, unwrap_shell) = match callee(node, input)? {
                "tools.exec_command" => ("cmd", false),
                "tools.shell_command" => ("command", true),
                _ => return None,
            };
            let value = shell_field(node, input, field);
            let backticks = value.is_some_and(|v| v.kind() != "string");
            let command = value.and_then(|v| plain_string(v, input));
            Some((
                command.map(|command| match unwrap_shell {
                    true => unwrap_codex_shell_command(&command).unwrap_or(command),
                    false => command,
                }),
                backticks,
            ))
        })
        .collect();
    // A partial list would hide the calls it leaves out, so backtick commands
    // show only when every call in the script reads.
    let whole = calls.iter().all(|(command, _)| command.is_some());
    calls
        .into_iter()
        .filter(|(_, backticks)| whole || !backticks)
        .filter_map(|(command, _)| command)
        .collect()
}

// codex-exec-wrapped-apply-patch-diff: Codex unified-exec expresses an
// apply_patch as a JS script that holds a "*** Begin Patch…" string literal
// and calls tools.apply_patch(...). Return that patch so the apply_patch
// rendering path can show a diff; None for any other script.
pub(crate) fn exec_wrapped_apply_patch(script: &str) -> Option<String> {
    if !script.contains("tools.apply_patch") {
        return None;
    }
    let tree = parse_script(script)?;
    let root = tree.root_node();
    nodes(root).find(|node| callee(*node, script) == Some("tools.apply_patch"))?;
    let found = nodes(root).find_map(|node| {
        let (quoted, patch) = string_literal(node, script)?;
        // A template that nests another, or holds only part of a patch,
        // is pieced together at run time: show the script.
        let pieced = quoted.kind() == "template_string"
            && (!patch.trim_end().ends_with("*** End Patch")
                || nodes(quoted).skip(1).any(|n| n.kind() == "template_string"));
        (!pieced && patch.trim_start().starts_with("*** Begin Patch")).then_some(patch)
    });
    found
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
    let mut cmds = st_codex_exec_cmds(raw);
    if cmds.is_empty() {
        cmds.push(raw.to_string());
    }
    (cmds, None)
}

#[derive(Debug, Clone, Copy)]
enum PatchOp {
    Add,
    Update,
    Delete,
}

const PATCH_HEADERS: [(&str, PatchOp); 3] = [
    ("*** Update File: ", PatchOp::Update),
    ("*** Add File: ", PatchOp::Add),
    ("*** Delete File: ", PatchOp::Delete),
];

/// What an `apply_patch` file line does, and to which path.
fn patch_header(line: &str) -> Option<(PatchOp, &str)> {
    PATCH_HEADERS
        .iter()
        .find_map(|(marker, op)| Some((*op, line.strip_prefix(marker)?)))
}

pub(crate) fn diff_patch_paths(patch: &str) -> Vec<String> {
    let mut paths = Vec::new();
    for line in patch.lines() {
        let candidate = patch_header(line)
            .map(|(_, path)| path)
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
    for (marker, _) in PATCH_HEADERS {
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
    patch.lines().find_map(patch_header).map_or_else(
        || "patch".to_string(),
        |(_, path)| format!("{} patch", path),
    )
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
        match patch_header(line) {
            Some((PatchOp::Add, p)) => {
                out.push("--- /dev/null".to_string());
                out.push(format!("+++ b/{}", p));
            }
            Some((PatchOp::Update, p)) => {
                out.push(format!("--- a/{}", p));
                out.push(format!("+++ b/{}", p));
            }
            Some((PatchOp::Delete, p)) => {
                out.push(format!("--- a/{}", p));
                out.push("+++ /dev/null".to_string());
            }
            None => out.push(line.to_string()),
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

    // `shell_call` reads a script the way the Transcript does.
    #[test]
    fn shell_call_reads_windows_shell_command_calls() {
        let raw = r#"await tools.shell_command({command: "git status", workdir: "C:\\r"});"#;
        assert_eq!(shell_call(raw).0, ["git status"]);
    }

    #[test]
    fn shell_call_decodes_escapes() {
        let raw = r#"await tools.exec_command({cmd: "printf 'a\tb' \x41 \ud83d\ude00"});"#;
        assert_eq!(shell_call(raw).0, ["printf 'a\tb' A \u{1F600}"]);
    }

    #[test]
    fn shell_call_ignores_cmd_outside_a_shell_call() {
        let raw = r#"const note = "cmd:'rm -rf x'"; await tools.other({cmd: "no"});"#;
        assert_eq!(shell_call(raw).0, [raw]);
    }

    #[test]
    fn backtick_commands_show_unless_they_substitute() {
        let fixed = "await tools.exec_command({cmd:`rg \\`x\\` .\nls`});";
        assert_eq!(st_codex_exec_cmds(fixed), ["rg `x` .\nls"]);
        let raw = "await tools.exec_command({cmd: String.raw`printf 'a\\n'`});";
        assert_eq!(st_codex_exec_cmds(raw), ["printf 'a\\n'"]);
        assert!(st_codex_exec_cmds("await tools.exec_command({cmd:`ls ${dir}`});").is_empty());
    }

    #[test]
    fn a_backtick_command_is_not_listed_beside_one_the_script_works_out() {
        let script = "tools.exec_command({cmd:`ls`}); tools.exec_command({cmd:`cat ${f}`});";
        assert!(st_codex_exec_cmds(script).is_empty());
        let script = "tools.exec_command({cmd:\"pwd\"}); tools.exec_command({cmd:`ls`}); tools.exec_command(c);";
        assert_eq!(st_codex_exec_cmds(script), ["pwd"]);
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

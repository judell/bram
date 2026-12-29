//! The root Makefile, read for its targets and Bram's saved-task comments.

use crate::shell_text::task_split_steps;

// Read by hand on purpose. Tried on 63 real Makefiles, `makefile-lossless` read
// only the `ifeq`/`ifdef` bodies in 2 of them better, and deeply nested `$(`
// overflows its stack, which ends the app. `tree-sitter-make` invented targets.

// --- issue-483-save-as-task: the root Makefile, read back ------------------
//
// A save writes a target plus a comment block recording how the agent sorted
// the cluster's spellings (the host can't recover that from the recipe):
//
//   # Saved by Bram from the agents' `cargo test` runs. Replaces:
//   #   cargo test pty_menu_tests  ->  make rust-tests-module M=pty_menu_tests
//   # Not a task: cargo test | grep "test result" (reads the output)
//   .PHONY: rust-tests-module
//
// Parsing is tolerant: unknown comment lines are ignored.

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MakeTargetDef {
    pub(crate) name: String,
    // Recipe lines as written, minus the tab and `@`/`-`/`+` prefixes.
    pub(crate) body: Vec<String>,
    // The same lines with `$(…)`/`${…}` removed, split into steps: what a
    // candidate's key is matched against.
    pub(crate) match_steps: Vec<String>,
    // 1-based physical lines: the rule's head, and its last recipe line.
    pub(crate) line: usize,
    pub(crate) end_line: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct MakeSavedBlock {
    // The cluster key named in the header's backticks ("" when absent).
    pub(crate) key: String,
    // (spelling, invocation) per `->` line.
    pub(crate) replaces: Vec<(String, String)>,
    // (spelling, why) per `Not a task:` line.
    pub(crate) not_tasks: Vec<(String, String)>,
    // 1-based physical line of the `# Saved by Bram` header.
    pub(crate) line: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParsedMakefile {
    pub(crate) targets: Vec<MakeTargetDef>,
    pub(crate) blocks: Vec<MakeSavedBlock>,
}

// Drop `$(…)` and `${…}` (balanced) and un-double `$$`.
fn task_strip_make_vars(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '$' {
            match chars.get(i + 1) {
                Some('$') => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                Some(&open) if open == '(' || open == '{' => {
                    let close = if open == '(' { ')' } else { '}' };
                    let mut depth = 0usize;
                    let mut j = i + 1;
                    while j < chars.len() {
                        if chars[j] == open {
                            depth += 1;
                        } else if chars[j] == close {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    i = j + 1;
                    continue;
                }
                _ => {}
            }
        }
        out.push(ch);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

// `#   <spelling>  ->  <invocation>`: two or more spaces either side of `->`.
fn task_parse_mapping_line(rest: &str) -> Option<(String, String)> {
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let mut from = 0usize;
    while let Some(off) = rest[from..].find("->") {
        let p = from + off;
        if rest[..p].ends_with("  ") && rest[p + 2..].starts_with("  ") {
            let spelling = rest[..p].trim();
            let invocation = rest[p + 2..].trim();
            if !spelling.is_empty() && !invocation.is_empty() {
                return Some((spelling.to_string(), invocation.to_string()));
            }
        }
        from = p + 2;
    }
    None
}

// `# Not a task: <spelling> (<why>)`; the why is the final balanced group.
fn task_parse_not_task_line(rest: &str) -> Option<(String, String)> {
    let body = rest.trim().strip_prefix("Not a task:")?.trim();
    if body.is_empty() {
        return None;
    }
    if body.ends_with(')') {
        let mut depth = 0i32;
        for (idx, c) in body.char_indices().rev() {
            if c == ')' {
                depth += 1;
            } else if c == '(' {
                depth -= 1;
                if depth == 0 {
                    let spelling = body[..idx].trim();
                    if spelling.is_empty() {
                        break;
                    }
                    let why = &body[idx + 1..body.len() - 1];
                    return Some((spelling.to_string(), why.trim().to_string()));
                }
            }
        }
    }
    Some((body.to_string(), String::new()))
}

fn task_push_recipe(parsed: &mut ParsedMakefile, current: &[usize], recipe: &str) {
    let recipe = recipe.trim().trim_start_matches(['@', '-', '+']).trim();
    if recipe.is_empty() || recipe.starts_with('#') {
        return;
    }
    let steps = task_split_steps(&task_strip_make_vars(recipe));
    for &ti in current {
        let t = &mut parsed.targets[ti];
        t.body.push(recipe.to_string());
        t.match_steps.extend(steps.iter().cloned());
    }
}

pub(crate) fn task_parse_makefile(text: &str) -> ParsedMakefile {
    let mut parsed = ParsedMakefile::default();
    // Backslash continuations joined into one logical line, with the
    // 1-based physical lines it spans.
    let mut lines: Vec<(String, usize, usize)> = Vec::new();
    let mut pending = String::new();
    let mut pending_start = 0usize;
    let mut last_no = 0usize;
    for (i, raw) in text.replace("\r\n", "\n").lines().enumerate() {
        let no = i + 1;
        last_no = no;
        if pending.is_empty() {
            pending_start = no;
        }
        if let Some(s) = raw.strip_suffix('\\') {
            pending.push_str(s);
            pending.push(' ');
            continue;
        }
        pending.push_str(raw);
        lines.push((std::mem::take(&mut pending), pending_start, no));
    }
    if !pending.is_empty() {
        lines.push((pending, pending_start, last_no));
    }
    let mut current: Vec<usize> = Vec::new();
    let mut block: Option<MakeSavedBlock> = None;
    let mut in_define = false;
    for (line, l_start, l_end) in &lines {
        let (l_start, l_end) = (*l_start, *l_end);
        let trimmed = line.trim();
        if in_define {
            if trimmed == "endef" {
                in_define = false;
            }
            continue;
        }
        if line.starts_with('\t') {
            if !current.is_empty() {
                task_push_recipe(&mut parsed, &current, trimmed);
                for &ti in &current {
                    parsed.targets[ti].end_line = l_end;
                }
            }
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('#') {
            if rest.trim_start().starts_with("Saved by Bram") {
                if let Some(b) = block.take() {
                    parsed.blocks.push(b);
                }
                let key = rest
                    .split('`')
                    .nth(1)
                    .map(|k| k.trim().to_string())
                    .unwrap_or_default();
                block = Some(MakeSavedBlock {
                    key,
                    line: l_start,
                    ..Default::default()
                });
            } else if let Some(b) = block.as_mut() {
                if let Some(m) = task_parse_mapping_line(rest) {
                    b.replaces.push(m);
                } else if let Some(n) = task_parse_not_task_line(rest) {
                    b.not_tasks.push(n);
                }
            }
            continue;
        }
        // Any other line ends a comment block and a recipe.
        if let Some(b) = block.take() {
            parsed.blocks.push(b);
        }
        current.clear();
        if trimmed == "define" || trimmed.starts_with("define ") {
            in_define = true;
            continue;
        }
        let Some((head, tail)) = line.split_once(':') else {
            continue;
        };
        let tail = match tail.strip_prefix(':') {
            Some(t) if t.starts_with('=') => continue, // `::=`
            Some(t) => t,                              // double-colon rule
            None if tail.starts_with('=') => continue, // `:=`
            None => tail,
        };
        if head.contains('=') || head.starts_with(char::is_whitespace) {
            continue;
        }
        let (deps, inline) = match tail.split_once(';') {
            Some((d, r)) => (d, Some(r)),
            None => (tail, None),
        };
        if deps.contains('=') {
            continue; // target-specific variable
        }
        for name in head.split_whitespace() {
            if name.starts_with('.')
                || name.contains('%')
                || !name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/'))
            {
                continue;
            }
            let ti = match parsed.targets.iter().position(|t| t.name == name) {
                Some(ti) => ti,
                None => {
                    parsed.targets.push(MakeTargetDef {
                        name: name.to_string(),
                        line: l_start,
                        ..Default::default()
                    });
                    parsed.targets.len() - 1
                }
            };
            parsed.targets[ti].end_line = parsed.targets[ti].end_line.max(l_end);
            current.push(ti);
        }
        if let Some(r) = inline {
            task_push_recipe(&mut parsed, &current, r);
        }
    }
    if let Some(b) = block.take() {
        parsed.blocks.push(b);
    }
    parsed
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // issue-483-save-as-task: the comment block a save writes.
    pub(crate) const SAVED_MAKEFILE: &str = "\
# Saved by Bram from the agents' `cargo test` runs. Replaces:
#   cargo test  ->  make rust-tests-all
#   cargo test --manifest-path src-tauri/Cargo.toml  ->  make rust-tests-all
#   cargo test pty_menu_tests  ->  make rust-tests-module M=pty_menu_tests
#   cargo test send_ledger    ->  make rust-tests-module M=send_ledger
# Not a task: cargo test 2>&1 | grep \"test result\" | head -1 (reads the output)
# An unknown line the parser ignores.
.PHONY: rust-tests-all rust-tests-module
rust-tests-all:
\t@cargo test --manifest-path src-tauri/Cargo.toml

rust-tests-module:
\tcargo test --manifest-path src-tauri/Cargo.toml $(M)

build:
\t-cargo build --manifest-path src-tauri/Cargo.toml
";

    #[test]
    fn parses_makefile_comment_block() {
        let mk = task_parse_makefile(SAVED_MAKEFILE);
        let names: Vec<&str> = mk.targets.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["rust-tests-all", "rust-tests-module", "build"]);
        assert_eq!(
            mk.targets[1].body,
            vec!["cargo test --manifest-path src-tauri/Cargo.toml $(M)"]
        );
        assert_eq!(
            mk.targets[1].match_steps,
            vec!["cargo test --manifest-path src-tauri/Cargo.toml"]
        );
        assert_eq!(
            mk.targets[2].body,
            vec!["cargo build --manifest-path src-tauri/Cargo.toml"]
        );
        assert_eq!(mk.blocks.len(), 1);
        let b = &mk.blocks[0];
        assert_eq!(b.key, "cargo test");
        assert_eq!(b.replaces.len(), 4);
        assert_eq!(
            b.replaces[2],
            (
                "cargo test pty_menu_tests".to_string(),
                "make rust-tests-module M=pty_menu_tests".to_string()
            )
        );
        assert_eq!(
            b.not_tasks,
            vec![(
                "cargo test 2>&1 | grep \"test result\" | head -1".to_string(),
                "reads the output".to_string()
            )]
        );
    }
}

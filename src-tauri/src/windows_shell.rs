//! Unwrapping PowerShell and `cmd` command lines.

use crate::shell_text::{split_words, task_split_steps, task_tokens};
use crate::text_codecs::st_decode_base64;

// codex-windows-shell-unwrap: PowerShell/cmd wrapper shapes, matched case-
// insensitively with any `.exe` suffix stripped. PowerShell preamble flags
// are skipped up to the command flag; `-EncodedCommand` is base64-encoded
// UTF-16LE. `-File` runs a script from disk, not an inline command — None.
pub(crate) fn unwrap_windows_shell_command(command: &str) -> Option<String> {
    let words = split_words(command, usize::MAX, true);
    if words.len() < 3 {
        return None;
    }
    let mut shell = words[0]
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(stripped) = shell.strip_suffix(".exe") {
        shell = stripped.to_string();
    }
    match shell.as_str() {
        "powershell" | "pwsh" => {
            let mut i = 1;
            while i < words.len() {
                let flag = words[i].to_ascii_lowercase();
                match flag.as_str() {
                    "-command" | "-c" => {
                        let rest = words[i + 1..].join(" ");
                        let rest = rest.trim();
                        return if rest.is_empty() {
                            None
                        } else {
                            Some(rest.to_string())
                        };
                    }
                    "-encodedcommand" | "-enc" | "-ec" | "-e" => {
                        return words
                            .get(i + 1)
                            .and_then(|b64| st_decode_base64(b64))
                            .and_then(|bytes| st_utf16le_to_string(&bytes));
                    }
                    "-file" => return None,
                    "-executionpolicy" | "-windowstyle" | "-version" | "-outputformat"
                    | "-inputformat" | "-psconsolefile" => i += 2,
                    f if f.starts_with('-') => i += 1,
                    _ => return None,
                }
            }
            None
        }
        "cmd" => {
            let flag = words[1].to_ascii_lowercase();
            if flag == "/c" || flag == "/k" {
                let rest = words[2..].join(" ");
                let rest = rest.trim();
                if rest.is_empty() {
                    None
                } else {
                    Some(rest.to_string())
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn st_utf16le_to_string(bytes: &[u8]) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    String::from_utf16(&units).ok()
}

// The argument at the start of `s`: a quoted string's contents (`"…"` with
// `\"` and `""` unescaped, `'…'` with `''` unescaped), anything after the
// closing quote dropped (output piped onward is not the task); unquoted, the
// rest of `s`.
pub(crate) fn task_take_wrapped_arg(s: &str) -> String {
    let s = s.trim_start();
    let Some(q) = s.chars().next().filter(|c| *c == '"' || *c == '\'') else {
        return s.to_string();
    };
    let mut out = String::new();
    let mut chars = s[1..].chars().peekable();
    while let Some(ch) = chars.next() {
        if q == '"' && ch == '\\' && chars.peek() == Some(&'"') {
            out.push('"');
            chars.next();
        } else if ch == q {
            if chars.peek() == Some(&q) {
                out.push(q);
                chars.next();
            } else {
                break;
            }
        } else {
            out.push(ch);
        }
    }
    out
}

// issue-483-tasks-unwrap-shell-wrappers: a step that only wraps another
// command (`powershell -Command "…"`, `cmd /c '…'`, `call x`, `timeout N x`)
// is replaced by the steps of the command inside, so the report judges what
// ran, not the wrapper. Each result may carry a bucket it must go to (a
// Windows `timeout /t` wait, a `call` of the VS environment script). A step
// that wraps nothing comes back as itself.
pub(crate) fn task_expand_wrappers(text: &str, depth: u8) -> Vec<(String, Option<usize>)> {
    let itself = || vec![(text.to_string(), None)];
    if depth >= 3 {
        return itself();
    }
    let toks = task_tokens(text);
    let Some(first) = toks.first().copied() else {
        return itself();
    };
    // Where a token starts in `text` (task_tokens returns slices of it).
    let offset = |t: &str| t.as_ptr() as usize - text.as_ptr() as usize;
    let base_raw = first.rsplit(['/', '\\']).next().unwrap_or(first);
    let base_owned = base_raw.to_ascii_lowercase();
    let base = base_owned.strip_suffix(".exe").unwrap_or(&base_owned);
    let inner = match base {
        "powershell" | "pwsh" => toks
            .iter()
            .position(|t| t.eq_ignore_ascii_case("-command") || t.eq_ignore_ascii_case("-c"))
            .and_then(|i| toks.get(i + 1))
            .map(|t| task_take_wrapped_arg(&text[offset(t)..])),
        "cmd" => toks
            .iter()
            .position(|t| t.eq_ignore_ascii_case("/c") || t.eq_ignore_ascii_case("//c"))
            .and_then(|i| toks.get(i + 1))
            .map(|t| task_take_wrapped_arg(&text[offset(t)..])),
        "call" => {
            let lower = text.to_ascii_lowercase();
            if lower.contains("vsdevcmd") || lower.contains("vcvars") {
                return vec![(text.to_string(), Some(3))];
            }
            toks.get(1).map(|t| text[offset(t)..].to_string())
        }
        "timeout" => {
            let Some(arg) = toks.get(1) else {
                return itself();
            };
            if arg.starts_with('/') {
                // Windows' `timeout /t N` is a wait.
                return vec![(text.to_string(), Some(3))];
            }
            let secs = arg.trim_end_matches(['s', 'm', 'h']);
            if secs.is_empty() || !secs.chars().all(|c| c.is_ascii_digit() || c == '.') {
                return itself();
            }
            toks.get(2).map(|t| text[offset(t)..].to_string())
        }
        _ => None,
    };
    let Some(inner) = inner.filter(|s| !s.trim().is_empty()) else {
        return itself();
    };
    task_split_steps(&inner)
        .iter()
        .flat_map(|s| task_expand_wrappers(s, depth + 1))
        .collect()
}

#[cfg(test)]
mod codex_windows_shell_tests {
    use crate::shell_text::unwrap_codex_shell_command;
    use crate::st_codex_tool_command_display;

    #[test]
    fn posix_bash_unwrap_unchanged() {
        assert_eq!(
            unwrap_codex_shell_command("/bin/bash -lc 'git status'").as_deref(),
            Some("git status")
        );
    }

    #[test]
    fn powershell_command_flag_with_preamble_unwraps() {
        assert_eq!(
            unwrap_codex_shell_command(r#"PowerShell.exe -NoProfile -Command "git status""#)
                .as_deref(),
            Some("git status")
        );
    }

    #[test]
    fn pwsh_short_flag_unwraps() {
        assert_eq!(
            unwrap_codex_shell_command(r#"pwsh -c "rg -n TODO src""#).as_deref(),
            Some("rg -n TODO src")
        );
    }

    #[test]
    fn cmd_slash_c_unwraps() {
        assert_eq!(
            unwrap_codex_shell_command("cmd /c dir /s").as_deref(),
            Some("dir /s")
        );
    }

    #[test]
    fn encoded_command_decodes_utf16le_base64() {
        assert_eq!(
            unwrap_codex_shell_command("powershell -EncodedCommand ZwBpAHQAIABzAHQAYQB0AHUAcwA=")
                .as_deref(),
            Some("git status")
        );
    }

    #[test]
    fn unknown_wrapper_stays_none() {
        assert_eq!(unwrap_codex_shell_command("python -c 'print(1)'"), None);
    }

    #[test]
    fn windows_paths_keep_their_backslashes() {
        for (wrapped, command) in [
            (
                r#"powershell.exe -NoProfile -Command "Get-Content C:\Users\jon\x""#,
                r"Get-Content C:\Users\jon\x",
            ),
            (r"cmd /c dir C:\Users", r"dir C:\Users"),
            (
                r#"C:\Windows\System32\cmd.exe /c "type a.txt""#,
                "type a.txt",
            ),
            (r#"pwsh -c "echo \"hi\" x""#, r#"echo "hi" x"#),
        ] {
            assert_eq!(
                unwrap_codex_shell_command(wrapped).as_deref(),
                Some(command)
            );
        }
    }

    // Pinned to the 2026-08-13 record from a native-Windows Codex session:
    // function_call name="shell_command", arguments carrying `command`
    // (raw PowerShell script, no wrapper), `workdir`, `timeout_ms`.
    #[test]
    fn shell_command_payload_projects_command_display() {
        let call = serde_json::json!({
            "type": "function_call",
            "name": "shell_command",
            "arguments": "{\"command\":\"$file = 'C:\\\\Users\\\\jon\\\\x.jsonl'\\nSelect-String -Path $file -Pattern 'shell_command'\",\"workdir\":\"C:\\\\Users\\\\jon\\\\bram\",\"timeout_ms\":10000}"
        });
        let display = st_codex_tool_command_display(&call);
        assert!(
            display.contains("Select-String -Path $file"),
            "display: {display}"
        );
    }
}

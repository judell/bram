//! Writing to the PTY, and telling typing from terminal noise.

use super::{
    append_bram_trace_line, bram_trace_enabled, bram_trace_preview, pty_menu_cell, pty_menu_clear,
    AppState, AGENT_INPUT_SUBMITTED_SINCE_LAUNCH,
};
use std::io::Write;
use tauri::{AppHandle, Emitter, State};

// terminal-attention-folder-trust-prompts: a write that is the terminal
// answering a query, not a person typing: DA1/DA2 (CSI ? … c, CSI > … c),
// cursor position (CSI row ; col R), and OSC 10/11/12 color replies.
pub(crate) fn is_terminal_query_reply(data: &str) -> bool {
    if let Some(body) = data.strip_prefix("\x1b[") {
        let params = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_digit() || c == ';' || c == '?' || c == '>')
        };
        if let Some(p) = body.strip_suffix('c') {
            return p.starts_with('?') || p.starts_with('>') || (!p.is_empty() && params(p));
        }
        if let Some(p) = body.strip_suffix('R') {
            return params(p) && p.contains(';');
        }
        return false;
    }
    if let Some(body) = data.strip_prefix("\x1b]") {
        let body = body
            .strip_suffix('\x07')
            .or_else(|| body.strip_suffix("\x1b\\"));
        return body.is_some_and(|b| {
            (b.starts_with("10;") || b.starts_with("11;") || b.starts_with("12;"))
                && b.contains("rgb:")
        });
    }
    false
}

// mouse-move-keeps-the-prompt: a write that is only SGR mouse reports nobody
// answers with: moves, drags, wheel scrolls and releases. A press is input
// (Claude's menus can be clicked). Claude Code and OpenCode ask for every
// move, so these arrive while a prompt waits.
//
// SGR (1006) and SGR-pixels (1016) look alike: CSI < b ; x ; y M|m. The legacy
// CSI M form isn't here: xterm.js sends it through onBinary, which main.js
// doesn't wire, so it never reaches the PTY.
pub(crate) fn is_passive_mouse_report(data: &str) -> bool {
    const MOTION: u16 = 32;
    const WHEEL: u16 = 64;
    let passive = |report: &str| {
        let Some(body) = report.strip_prefix("\x1b[<") else {
            return false;
        };
        let (params, release) = match (body.strip_suffix('M'), body.strip_suffix('m')) {
            (Some(p), _) => (p, false),
            (_, Some(p)) => (p, true),
            _ => return false,
        };
        let params: Vec<Option<u16>> = params.split(';').map(|n| n.parse().ok()).collect();
        // A release only ends a press that already counted.
        matches!(params[..], [Some(b), Some(_), Some(_)] if release || b & (MOTION | WHEEL) != 0)
    };
    // One write can hold several reports; all of them must be passive.
    !data.is_empty() && data.split_inclusive(['M', 'm']).all(passive)
}

fn pty_escape_is_user_interrupt_source(caller_hint: &str) -> bool {
    !matches!(
        caller_hint,
        "agent-switch-escape" | "agent-reload-escape" | "agent-new-escape" | "agent-fresh-escape"
    )
}

#[cfg(test)]
mod pty_escape_source_tests {
    #[test]
    fn shell_control_escapes_are_not_user_interrupts() {
        for hint in ["switch", "reload", "new", "fresh"] {
            let hint = format!("agent-{hint}-escape");
            assert!(!super::pty_escape_is_user_interrupt_source(&hint));
        }
        assert!(super::pty_escape_is_user_interrupt_source(
            "pty-intent-sendKeys"
        ));
        assert!(super::pty_escape_is_user_interrupt_source("unknown"));
    }
}

// Shared body of `pty_write` so the disk-mediated relay (#86) can write
// queued intents through the same trace + menu-clear + auth-record
// pipeline as direct callers. `caller_hint` flows into the `[pty-out]`
// trace so we can distinguish direct writes from `pty-intent-*` drains
// at investigation time.

fn pty_write_submits_input(data: &str, caller_hint: &str) -> bool {
    let launch_command = caller_hint == "agent-autostart"
        || (caller_hint.starts_with("agent-") && caller_hint.ends_with("-launch"));
    data.contains('\r') && !launch_command && !is_terminal_query_reply(data)
}

#[cfg(test)]
mod pty_write_submits_input_tests {
    use super::pty_write_submits_input as submits;

    #[test]
    fn launch_commands_are_not_messages() {
        for hint in [
            "agent-autostart",
            "agent-switch-launch",
            "agent-new-launch",
            "agent-reload-launch",
            "agent-fresh-launch",
        ] {
            assert!(!submits("\x15codex resume --last\r", hint), "{hint}");
        }
    }

    #[test]
    fn an_enter_from_anything_else_is() {
        assert!(submits("\r", "unknown"));
        assert!(submits("\r", "agent-first-command-submit"));
        assert!(submits("\r", "send-ledger-submit-nudge"));
        assert!(submits("1\r", "pty-intent-toTurn"));
        assert!(!submits("hello", "unknown"));
        assert!(!submits("\x1b", "agent-switch-escape"));
    }
}

pub(crate) fn pty_write_internal<R: tauri::Runtime>(
    app: &AppHandle<R>,
    state: &State<'_, AppState>,
    data: &str,
    caller_hint: &str,
) -> Result<(), String> {
    if pty_write_submits_input(data, caller_hint)
        && !AGENT_INPUT_SUBMITTED_SINCE_LAUNCH.swap(true, std::sync::atomic::Ordering::SeqCst)
        && bram_trace_enabled()
    {
        append_bram_trace_line(
            app,
            "agent-status",
            &format!("op=input-since-launch caller_hint={}", caller_hint),
        );
    }
    if bram_trace_enabled() && !data.is_empty() {
        append_bram_trace_line(
            app,
            "pty-out",
            &format!(
                "bytes={} preview={} caller_hint={}",
                data.len(),
                bram_trace_preview(data, 80),
                caller_hint,
            ),
        );
    }
    if !data.is_empty() {
        // \x1b[O (focus-out) and \x1b[I (focus-in) are pure focus-tracking
        // escape sequences that xterm.js emits as side effects of its
        // iframe gaining/losing focus — not user keystrokes. Dismissing
        // a permission menu on these dismisses it prematurely when the
        // user clicks a drawer menu button (which moves focus away from
        // the terminal). Skip the menu-clear for these specific 3-byte
        // sequences; still write them to the PTY (Claude Code may use
        // the focus signal). Closes #94.
        let is_focus_track = data == "\x1b[O" || data == "\x1b[I";
        let is_control_escape = data == "\x1b" && !pty_escape_is_user_interrupt_source(caller_hint);
        // terminal-attention-folder-trust-prompts: xterm.js answers the
        // CLI's own terminal queries (device attributes, cursor position,
        // colors) by writing replies into the PTY. Those aren't keystrokes,
        // and pty_menu_clear drains the tail: Claude's trust dialog painted
        // at 19:03:12.44Z in tau-accounting and the ESC[?1;2c reply 200 ms
        // later wiped it, so the attention check read an empty tail.
        let is_query_reply = is_terminal_query_reply(data);
        // Clearing would take the question off the pane and mark it answered.
        let is_mouse_report = is_passive_mouse_report(data);
        if !is_focus_track && !is_control_escape && !is_query_reply && !is_mouse_report {
            pty_menu_clear(app, data);
        } else if bram_trace_enabled() {
            let tool = pty_menu_cell()
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|m| m.tool.clone()))
                .unwrap_or_default();
            if !tool.is_empty() || is_control_escape {
                append_bram_trace_line(
                    app,
                    "pty-menu",
                    &format!(
                        "state=preserved tool={} reason={} preview={}",
                        tool,
                        if is_control_escape {
                            "control-escape"
                        } else if is_mouse_report {
                            "mouse-report"
                        } else {
                            "focus-track"
                        },
                        bram_trace_preview(data, 16),
                    ),
                );
            }
        }
        // #210 characterization: emit bare user Esc so the parent shell, which
        // owns the xterm grid, can snapshot the terminal and capture the
        // agent's post-Esc bytes. Shell-control Esc origins (agent switch/
        // reload) deliberately bypass this event: they still go to the PTY,
        // but should not run user-interrupt diagnostics or xterm capture.
        // Emitted before the write so the snapshot has a chance to run ahead
        // of the agent's repaint.
        if data == "\x1b" && pty_escape_is_user_interrupt_source(caller_hint) {
            let _ = app.emit("pty-esc-sent", serde_json::json!({ "source": caller_hint }));
        }
        // #210 follow-up: a toTurn submit (an agent-pane send) reached the PTY.
        // Emit so the parent shell can capture whether the message actually
        // submitted or got stranded in the input ("needed a newline"). Only the
        // submit-bearing write carries \r (the Windows payload chunk does not),
        // so this fires once per send on both platforms.
        // trace-new-session-brief-submit: the ledger's nudge CR too, so a
        // strand shows the screen after the retry as well.
        if (caller_hint.starts_with("pty-intent-toTurn")
            || caller_hint == "send-ledger-submit-nudge")
            && data.contains('\r')
        {
            let _ = app.emit(
                "pty-send-sent",
                serde_json::json!({ "source": caller_hint }),
            );
        }
    }
    let mut guard = state.0.lock().unwrap();
    let pty = guard.as_mut().ok_or("pty not started")?;
    pty.writer
        .write_all(data.as_bytes())
        .map_err(|e| e.to_string())?;
    pty.writer.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod terminal_query_reply_tests {
    use super::is_terminal_query_reply;

    #[test]
    fn terminal_query_replies_are_not_user_input() {
        assert!(is_terminal_query_reply("\x1b[?1;2c"));
        assert!(is_terminal_query_reply("\x1b[>0;276;0c"));
        assert!(is_terminal_query_reply("\x1b[12;40R"));
        assert!(is_terminal_query_reply("\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\"));
        assert!(is_terminal_query_reply("\x1b]10;rgb:ffff/ffff/ffff\x07"));
        assert!(!is_terminal_query_reply("c"));
        assert!(!is_terminal_query_reply("1\r"));
        assert!(!is_terminal_query_reply("\x1b[A"));
        assert!(!is_terminal_query_reply("\x1b"));
    }
}

#[cfg(test)]
mod passive_mouse_report_tests {
    use super::is_passive_mouse_report as passive;

    #[test]
    fn moves_drags_scrolls_and_releases_are_not_input() {
        // The move seen on 2026-12-31, then one with shift, alt and ctrl.
        assert!(passive("\x1b[<35;55;43M"));
        assert!(passive("\x1b[<63;55;43M"));
        // Drags with the left, middle and right button.
        for b in [32, 33, 34] {
            assert!(passive(&format!("\x1b[<{b};10;5M")), "{b}");
        }
        // Wheel up, down, left, right, and ctrl + wheel up.
        for b in [64, 65, 66, 67, 80] {
            assert!(passive(&format!("\x1b[<{b};10;5M")), "{b}");
        }
        // The release after a press, and SGR-pixels coordinates.
        assert!(passive("\x1b[<0;10;5m"));
        assert!(passive("\x1b[<35;1204;877M"));
        // Several reports in one write.
        assert!(passive("\x1b[<35;55;43M\x1b[<35;56;43M\x1b[<65;56;43M"));
    }

    #[test]
    fn presses_keys_and_mixes_are_input() {
        // Left, middle, right, ctrl + left, and an extra side button.
        for b in [0, 1, 2, 16, 128] {
            assert!(!passive(&format!("\x1b[<{b};10;5M")), "{b}");
        }
        for data in [
            "",
            "1",
            "\r",
            "\x1b",
            "\x1b[A",
            "\x1b[<",
            "\x1b[<35;55M",
            "\x1b[<35;55;43",
            "\x1b[<35;55;43;1M",
            "\x1b[<35;;43M",
            "\x1b[<35;55;43M1",
            "1\x1b[<35;55;43M",
            "\x1b[<35;55;43M\x1b",
            "\x1b[<35;55;43M\x1b[<0;55;43M",
        ] {
            assert!(!passive(data), "{data:?}");
        }
    }
}

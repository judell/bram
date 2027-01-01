"""Where a Bram project's state folder is: `.bram/`.

The same rule as the host's `bram_state_dir` (src-tauri/src/lib.rs) for a
writable project: `<root>/.bram`. There is no startup move (removed in 1.0):
Bram doesn't look for state in the pre-0.8.4 `resources/`, and a project's
`resources/` is its own. The one exception is the host's: the home
directory, where `~/.bram` is the machine folder (it holds the
bram-guard link), never a project's state, so a home root answers
`resources` there as it does in the host, and nothing is ever read from or
written to `~/.bram` as state.

Scripts import it as a sibling (`import bram_state`): the script's own
directory is on sys.path even under `python3 -I`.
"""

from __future__ import annotations

import os
from pathlib import Path

STATE_DIR_NEW = ".bram"
# The host's answer for a home root only (see above).
_HOME_STATE_DIR = "resources"


def _is_home(root: Path) -> bool:
    home = os.path.expanduser("~")
    if not home or home == "~":
        return False
    try:
        return Path(root).resolve() == Path(home).resolve()
    except OSError:
        return False


def is_bram_state_dir(root: Path | str) -> bool:
    """Is `<root>/.bram` Bram's (#469)? Every folder Bram makes carries
    `.migrated-from` or a `.gitignore` of exactly `*`; a `.bram/` with
    neither belongs to something else (the host then holds the start). A
    folder carrying an unfinished uninstall's note is not Bram's whatever
    markers survived (`is_uninstall_leftover`)."""
    dot = Path(root) / STATE_DIR_NEW
    if (dot / UNINSTALL_INCOMPLETE).is_file():
        return False
    if (dot / ".migrated-from").exists():
        return True
    try:
        return (dot / ".gitignore").read_text(encoding="utf-8").strip() == "*"
    except OSError:
        return False


# judell/bram#522: Bram's own state entries (BRAM_OWNED_ENTRIES in
# src-tauri/src/lib.rs, less the seeded ones). scripts/tests/test_bram_state.py
# compares these lists with the host's.
_BRAM_FILES = (
    "worklist.json", "audit-ledger.jsonl", "bram-port.lock", "build-log.jsonl",
    "codex-permission-hook-capture.jsonl", "settings.json",
)
_BRAM_DIRS = (
    "worklist-drafts", "worklist-history", "feedback-drafts", "feedback-history",
    "session-digests", "handoffs", "outbound-turns", "bram-traces",
    "message-drafts", "queue-drafts", "startup-traces",
)
_REAL_STATE = ("worklist.json", ".worklist-authorization.json", "worklist-drafts")


# The dotfiles Bram writes by name (not "any dotfile": another tool's
# `.someothertool` must keep the folder foreign).
_BRAM_DOTFILES = (
    ".settings-note", ".bram-port", ".bram-port.json", ".bram-guard-target",
    ".bram-queue.json", ".bram-message-draft.json", ".inflight-claim.json",
    ".delegated-bindings.json", ".subagent-starts.json", ".claim-intervals.json",
    ".pty-intent.jsonl", ".worklist-authorization.json",
    ".worklist-authorization-parked.json", ".worklist-intent.json",
    ".worklist-result.json", ".worklist-push-mirror.json",
    ".worklist-issue-close.json", ".worklist-plan.json",
    ".worklist-direct-edit.json", ".codex-reload-target.json",
    ".pending-session-title.json", ".host-notes.json", ".needs-you-dismissed.json",
    ".turn-context.json", ".worklist-wait.json", ".target-server-pid",
    ".uninstall-incomplete",
)
# uninstall-quit-and-hold-fixes: the note an unfinished uninstall leaves.
UNINSTALL_INCOMPLETE = ".uninstall-incomplete"


def _is_bram_entry(name: str) -> bool:
    if name.startswith("."):
        return any(name == f or name.startswith(f + ".") for f in _BRAM_DOTFILES)
    if name in _BRAM_DIRS:
        return True
    # A file entry also covers its temp and backup siblings (name.tmp.N).
    return any(name == f or name.startswith(f + ".") for f in _BRAM_FILES)


def _is_os_junk(name: str) -> bool:
    return (
        name == ".DS_Store"
        or name.startswith("._")
        or name.lower() in ("thumbs.db", "desktop.ini")
    )


def is_uninstall_leftover(root: Path | str) -> bool:
    """Is `<root>/.bram` what an unfinished uninstall left, carrying
    `.uninstall-incomplete`? The note outranks the markers and the unmarked
    rule. Mirror of `is_uninstall_leftover` in guard_policy.rs."""
    dot = Path(root) / STATE_DIR_NEW
    return dot.is_dir() and (dot / UNINSTALL_INCOMPLETE).is_file()


def is_unmarked_bram_dir(root: Path | str) -> bool:
    """Is `<root>/.bram` Bram's own folder that lost its marker (#522)? No
    marker, but every entry is one of Bram's and at least one is real state
    (the board, its drafts, the approval record). Any other entry, or a
    `.gitignore` that isn't the marker, keeps it foreign; an unfinished
    uninstall's leftover is its own case. Mirror of `is_unmarked_bram_dir` in
    guard_policy.rs."""
    dot = Path(root) / STATE_DIR_NEW
    if (
        not dot.is_dir()
        or is_bram_state_dir(root)
        or (dot / ".gitignore").exists()
        or is_uninstall_leftover(root)
    ):
        return False
    try:
        names = [e.name for e in dot.iterdir()]
    except OSError:
        return False
    # OS-written junk is neutral: neither Bram's nor foreign, no proof of state.
    names = [n for n in names if not _is_os_junk(n)]
    return (
        bool(names)
        and all(_is_bram_entry(n) for n in names)
        and any(n in _REAL_STATE for n in names)
    )


def state_dir_name(root: Path | str) -> str:
    return _HOME_STATE_DIR if _is_home(Path(root)) else STATE_DIR_NEW


def state_dir(root: Path | str) -> Path:
    return Path(root) / state_dir_name(root)


def port_file(root: Path | str) -> Path:
    return state_dir(root) / ".bram-port"


def trace_dir(root: Path | str) -> Path:
    return state_dir(root) / "bram-traces"


def trace_log(root: Path | str) -> Path:
    return trace_dir(root) / "bram-trace.log"

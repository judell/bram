"""The state-folder resolver: `.bram/` (issue-469-retire-resources)."""

import importlib.util
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location("bram_state", SCRIPTS / "bram_state.py")
assert SPEC and SPEC.loader
bram_state = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(bram_state)


def _bash() -> str | None:
    # On Windows, PATH can put WSL's bash.exe ahead of Git Bash, which the
    # scripts actually run under; use the one beside git.
    if os.name == "nt":
        git = shutil.which("git")
        if git:
            for rel in ("../bin/bash.exe", "../usr/bin/bash.exe", "../../bin/bash.exe"):
                candidate = (Path(git).parent / rel).resolve()
                if candidate.is_file():
                    return str(candidate)
        return None
    return shutil.which("bash")


BASH = _bash()


def host_owned_entries() -> list[tuple[str, str]]:
    """(name, kind) of each state-folder entry in the host's
    BRAM_OWNED_ENTRIES. `seeded(..)` entries don't match: they live outside."""
    src = SCRIPTS.parent / "src-tauri" / "src"
    body = (src / "lib.rs").read_text(encoding="utf-8")
    body = body.split("const BRAM_OWNED_ENTRIES", 1)[1].split("\n};", 1)[0]
    policy = (src / "guard_policy.rs").read_text(encoding="utf-8")
    note = re.search(r'UNINSTALL_INCOMPLETE: &str = ("[^"]*")', policy)[1]
    body = body.replace("guard_policy::UNINSTALL_INCOMPLETE", note)
    # Any other non-literal name is captured unquoted and fails the comparison.
    found = re.findall(r'\bowned(?:_tab)?\(\s*("[^"]*"|[\w:]+),\s*(\w+)', body)
    return [(name.strip('"'), kind) for name, kind in found]


class OwnedEntriesTests(unittest.TestCase):
    def test_the_lists_match_the_host(self) -> None:
        # "" is the any-dotfile entry, which the unmarked rule leaves out.
        host = [(name, kind) for name, kind in host_owned_entries() if name]
        self.assertCountEqual(bram_state._BRAM_DIRS, [n for n, k in host if k == "Dir"])
        self.assertCountEqual(
            bram_state._BRAM_FILES + bram_state._BRAM_DOTFILES,
            [n for n, k in host if k != "Dir"],
        )


class StateDirTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory(prefix="bram-state-test-")
        self.root = Path(self.temp.name)

    def tearDown(self) -> None:
        self.temp.cleanup()

    def sh_state_dir(self) -> str:
        script = f'. "{(SCRIPTS / "bram-state.sh").as_posix()}"; bram_state_dir "$1"'
        out = subprocess.run(
            [BASH, "-c", script, "bram-state-test", self.root.as_posix()],
            check=True,
            text=True,
            stdout=subprocess.PIPE,
        ).stdout.strip()
        return out.rsplit("/", 1)[-1]

    def assert_resolves(self, name: str) -> None:
        self.assertEqual(bram_state.state_dir(self.root), self.root / name)
        self.assertEqual(bram_state.port_file(self.root), self.root / name / ".bram-port")
        self.assertEqual(bram_state.trace_dir(self.root), self.root / name / "bram-traces")
        self.assertEqual(
            bram_state.trace_log(self.root), self.root / name / "bram-traces" / "bram-trace.log"
        )
        if BASH:
            self.assertEqual(self.sh_state_dir(), name)

    def test_only_resources_still_names_bram(self) -> None:
        # The pre-0.8.4 folder is never read: it is the project's own.
        (self.root / "resources").mkdir()
        (self.root / "resources" / ".bram-port").write_text("1\n")
        self.assert_resolves(".bram")

    def test_only_bram(self) -> None:
        (self.root / ".bram").mkdir()
        (self.root / ".bram" / ".gitignore").write_text("*\n")
        self.assert_resolves(".bram")
        self.assertTrue(bram_state.is_bram_state_dir(self.root))

    def test_migrated_from_marker_counts(self) -> None:
        (self.root / ".bram").mkdir()
        (self.root / ".bram" / ".migrated-from").write_text("x 2026-11-11T00:00:00Z\n")
        self.assertTrue(bram_state.is_bram_state_dir(self.root))
        self.assert_resolves(".bram")

    def test_foreign_bram_is_not_bram_state(self) -> None:
        # #469: another tool's .bram/ (no marker) is not Bram's; the host
        # holds that start, and no script falls back to resources/.
        (self.root / "resources").mkdir()
        (self.root / ".bram").mkdir()
        (self.root / ".bram" / "index.json").write_text("{}\n")
        self.assertFalse(bram_state.is_bram_state_dir(self.root))
        (self.root / ".bram" / ".gitignore").write_text("node_modules\n")
        self.assertFalse(bram_state.is_bram_state_dir(self.root))
        self.assert_resolves(".bram")

    def _dot(self, files=(), dirs=()) -> Path:
        dot = self.root / ".bram"
        dot.mkdir()
        for f in files:
            (dot / f).write_text("{}\n")
        for d in dirs:
            (dot / d).mkdir()
        return dot

    def test_unmarked_bram_is_told_from_foreign(self) -> None:
        # #522: Bram's own entries with real state, no marker.
        dot = self._dot(["worklist.json", ".bram-port"], ["worklist-drafts"])
        self.assertTrue(bram_state.is_unmarked_bram_dir(self.root))
        self.assertFalse(bram_state.is_bram_state_dir(self.root))
        (dot / "index-1.json").write_text("{}\n")
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))

    def test_uninstall_leftover_is_its_own_case(self) -> None:
        # uninstall-quit-and-hold-fixes: the note wins over "unmarked".
        dot = self._dot(["worklist.json"], ["worklist-drafts"])
        self.assertTrue(bram_state.is_unmarked_bram_dir(self.root))
        self.assertFalse(bram_state.is_uninstall_leftover(self.root))
        (dot / bram_state.UNINSTALL_INCOMPLETE).write_text("{}\n")
        self.assertTrue(bram_state.is_uninstall_leftover(self.root))
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))
        # A marker that survived the aborted deletion doesn't make it Bram's.
        (dot / ".migrated-from").write_text("resources\n")
        self.assertTrue(bram_state.is_uninstall_leftover(self.root))
        self.assertFalse(bram_state.is_bram_state_dir(self.root))
        (dot / bram_state.UNINSTALL_INCOMPLETE).unlink()
        self.assertFalse(bram_state.is_uninstall_leftover(self.root))
        self.assertTrue(bram_state.is_bram_state_dir(self.root))

    def test_unmarked_bram_needs_real_state(self) -> None:
        self._dot([".bram-port"], ["bram-traces"])
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))

    def test_unmarked_bram_refuses_a_foreign_gitignore_or_dotfile(self) -> None:
        dot = self._dot(["worklist.json"])
        self.assertTrue(bram_state.is_unmarked_bram_dir(self.root))
        (dot / ".someothertool").write_text("x")
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))
        (dot / ".someothertool").unlink()
        (dot / ".gitignore").write_text("node_modules\n")
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))

    def test_unmarked_bram_ignores_os_junk(self) -> None:
        dot = self._dot(["worklist.json", ".DS_Store", "Thumbs.db", "._worklist.json"])
        self.assertTrue(bram_state.is_unmarked_bram_dir(self.root))
        for f in dot.iterdir():
            if f.name != ".DS_Store":
                f.unlink()
        self.assertFalse(bram_state.is_unmarked_bram_dir(self.root))

    def test_home_bram_is_ignored(self) -> None:
        # ~/.bram is the machine folder: the host answers resources there.
        (self.root / ".bram").mkdir()
        (self.root / ".bram" / ".gitignore").write_text("*\n")
        saved = {k: os.environ.get(k) for k in ("HOME", "USERPROFILE")}
        os.environ["HOME"] = os.environ["USERPROFILE"] = str(self.root)
        try:
            self.assert_resolves("resources")
        finally:
            for k, v in saved.items():
                if v is None:
                    os.environ.pop(k, None)
                else:
                    os.environ[k] = v


class BuildLogTests(unittest.TestCase):
    """build.sh logs into Bram's folder and never makes one: a `.bram/` with
    no marker holds Bram's start as another tool's."""

    @unittest.skipIf(os.name == "nt", "Windows builds through build.ps1")
    def test_a_build_logs_only_where_bram_has_run(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "checkout"
            (root / "scripts").mkdir(parents=True)
            for name in ("build.sh", "bram-state.sh"):
                shutil.copy(SCRIPTS / name, root / "scripts" / name)
            cargo = Path(folder) / "bin" / "cargo"
            cargo.parent.mkdir()
            cargo.write_text("#!/bin/sh\nexit 0\n")
            cargo.chmod(0o755)
            env = {
                **os.environ, "HOME": folder, "CARGO_TARGET_DIR": str(root / "target"),
                "PATH": f"{cargo.parent}{os.pathsep}{os.environ['PATH']}",
            }

            def build() -> None:
                done = subprocess.run(
                    ["bash", str(root / "scripts" / "build.sh")],
                    env=env, capture_output=True, text=True,
                )
                self.assertEqual((done.returncode, done.stderr), (0, ""))

            build()
            self.assertFalse((root / ".bram").exists())
            (root / ".bram").mkdir()
            build()
            log = root / ".bram" / "build-log.jsonl"
            self.assertEqual(len(log.read_text().splitlines()), 1)


if __name__ == "__main__":
    unittest.main()

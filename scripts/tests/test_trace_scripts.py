import gzip
import os
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


SCRIPTS = Path(__file__).parents[1]


def run(script, *args, stdin=""):
    return subprocess.run(
        [sys.executable, str(SCRIPTS / script), *args],
        input=stdin,
        capture_output=True,
        text=True,
    )


class NormalizeTraceTests(unittest.TestCase):
    def test_a_polling_route_does_not_take_its_sub_routes(self):
        ts = "[2026-12-20T00:00:00.000Z] [route] "
        lines = [
            f"{ts}phase={phase} method=GET path={path} {rest}"
            for path in ("__worklist", "__worklist/resolve")
            for phase, rest in (("entry", "query= correlation_id=1"), ("exit", "status=200"))
        ]
        out = run("normalize-trace.py", stdin="\n".join(lines) + "\n").stdout.splitlines()
        self.assertEqual(len(out), 2, out)
        self.assertTrue(all("path=__worklist/resolve" in line for line in out), out)


class TruncatedArchiveTests(unittest.TestCase):
    def test_a_cut_archive_is_read_as_far_as_it_goes(self):
        text = "".join(
            f'[2026-12-20T00:{i // 60:02}:{i % 60:02}.000Z] [iframe] subkind=heartbeat-drift '
            f'{{"drift_ms": {i * 7919 % 5000}, "focused": true}}\n'
            for i in range(3000)
        )
        with tempfile.TemporaryDirectory() as folder:
            cut = Path(folder) / "cut.log.gz"
            cut.write_bytes(gzip.compress(text.encode())[:-2000])
            for script, args in (
                ("ui-health.py", []),
                ("pane-age-health.py", ["--projects-dir", folder]),
            ):
                done = run(script, str(cut), *args)
                self.assertEqual(done.returncode, 0, done.stderr)
                self.assertIn("is cut short", done.stderr)
                self.assertTrue(done.stdout)


class PaneAgeTests(unittest.TestCase):
    def test_every_agents_session_is_sized(self):
        root = str(SCRIPTS.parent)
        export = re.sub(r"[/\\:]", "-", root)
        with tempfile.TemporaryDirectory() as folder:
            home = Path(folder)
            env = {**os.environ, "HOME": folder, "USERPROFILE": folder}
            env["LOCALAPPDATA"] = env["XDG_CACHE_HOME"] = str(home / "cache")
            cache = home / ("Library/Caches" if sys.platform == "darwin" else "cache") / "org.xmlui.bram"
            files = {
                "claude": home / ".claude/projects" / re.sub(r"[^A-Za-z0-9]", "-", root),
                "rollout-x": home / ".codex/sessions/2026/12/20",
                "ses_x": cache / "opencode-sessions-v2" / export,
                "agy": cache / "antigravity-sessions-v5" / export,
            }
            lines = ["[2026-12-20T00:00:00.000Z] [route] phase=entry method=GET path=__app-info"]
            for n, sid in enumerate([*files, "deleted"], 1):
                if sid in files:
                    files[sid].mkdir(parents=True)
                    (files[sid] / f"{sid}.jsonl").write_text('{"timestamp":"2026-12-20T00:00:00.000Z"}\n')
                lines.append(
                    f"[2026-12-20T00:0{n}:00.000Z] [iframe] subkind=projected-turns "
                    f'{{"reason":"tick","sid":"{sid}","ms":5}}'
                )
            log = home / "trace.log"
            log.write_text("\n".join(lines) + "\n")
            done = subprocess.run(
                [sys.executable, str(SCRIPTS / "pane-age-health.py"), str(log)],
                capture_output=True, text=True, env=env,
            )
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn("ticks used 5 of 5, 4 with a session size", done.stdout)


class DiffTraceTests(unittest.TestCase):
    def diff(self, before, after):
        with tempfile.TemporaryDirectory() as folder:
            files = [Path(folder) / name for name in ("before", "after")]
            for file, text in zip(files, (before, after)):
                file.write_text(text)
            return subprocess.run(
                ["bash", str(SCRIPTS / "diff-trace.sh"), *map(str, files)],
                capture_output=True,
                text=True,
            )

    def test_snapshots_with_nothing_to_match_are_still_compared(self):
        same = self.diff("[turn] op=a\n", "[turn] op=a\n")
        self.assertIn("No structural differences detected.", same.stdout)
        self.assertEqual(same.returncode, 0)
        added = self.diff("plain\n", "[turn] op=a\n")
        self.assertIn("+ [turn]", added.stdout)
        self.assertIn("~ [turn]  before=0  after=1", added.stdout)
        self.assertEqual(added.returncode, 1)


class ArchivedReportTests(unittest.TestCase):
    """A decision note asks for this report to be rerun."""

    def test_send_switch_report_runs_and_splits_by_kind(self):
        with tempfile.TemporaryDirectory() as folder:
            trace = Path(folder) / ".bram" / "bram-traces" / "bram-trace.log"
            trace.parent.mkdir(parents=True)
            trace.write_text(
                '[2026-12-20T00:00:00.000Z] [iframe] subkind=send-followup '
                '{"field_kind":"approved","op":"send","sendId":1,"tab":"worklist"}\n'
            )
            done = run("archive/send-switch-report.py", folder)
            self.assertEqual(done.returncode, 0, done.stderr)
            self.assertIn("worklist/approved", done.stdout)

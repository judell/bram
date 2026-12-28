import gzip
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

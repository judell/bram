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

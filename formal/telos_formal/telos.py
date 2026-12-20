"""The real implementation: the `telos` CLI of some build, asked over stdin.

`check` is the Rust checker (crates/telos-check); `run` loads through the checker and
executes with the Rust runtime (crates/telos-runtime). Exit statuses are the CLI's
documented ones (crates/telos-cli/src/exit.rs).
"""

from __future__ import annotations

import os
import re
import subprocess
from dataclasses import dataclass, field

DIAG = re.compile(r"^(?P<file>[^:\n]*):(?P<line>\d+):(?P<col>\d+): (?P<sev>\w+)\[(?P<code>[\w-]+)\]: (?P<msg>.*)$", re.M)
STATUS = re.compile(r"^[^:\n]*: (verified|incomplete|rejected)$", re.M)

EXIT_OK, EXIT_REJECTED, EXIT_INCOMPLETE, EXIT_ERR, EXIT_DEFECT = 0, 1, 2, 3, 4


@dataclass
class Diagnostic:
    line: int
    severity: str
    code: str
    message: str


@dataclass
class Checked:
    status: str  # verified | incomplete | rejected | crashed
    diagnostics: list = field(default_factory=list)
    raw: str = ""

    def errors(self):
        return [d for d in self.diagnostics if d.severity == "error"]

    def codes(self):
        return sorted({d.code for d in self.errors()})


@dataclass
class Ran:
    exit: int
    stdout: str
    stderr: str

    @property
    def defect(self) -> bool:
        return self.exit == EXIT_DEFECT


def telos_bin() -> str:
    return os.environ.get("TELOS_BIN") or os.path.join(os.path.dirname(__file__), "..", "..", "target", "debug", "telos")


def _call(args, text, timeout=60):
    return subprocess.run([telos_bin(), *args, "-"], input=text, capture_output=True, text=True, timeout=timeout)


def check(text: str) -> Checked:
    p = _call(["check"], text)
    out = p.stdout + p.stderr
    m = STATUS.search(out)
    if not m or p.returncode not in (0, 1, 2):
        return Checked("crashed", raw=f"exit {p.returncode}\n{out}")
    diags = [Diagnostic(int(d["line"]), d["sev"], d["code"], d["msg"]) for d in DIAG.finditer(out)]
    return Checked(m.group(1), diags, out)


def run(text: str) -> Ran:
    p = _call(["run"], text)
    return Ran(p.returncode, p.stdout, p.stderr)


def ints(stdout: str) -> list[int]:
    """The integers of a printed `List<Int>`."""
    return [int(x) for x in re.findall(r"-?\d+", stdout)]

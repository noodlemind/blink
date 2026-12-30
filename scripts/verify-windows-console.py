#!/usr/bin/env python3
"""Drives Blink's full-screen mode in a real Windows console (ConPTY). Needs pywinpty."""

from __future__ import annotations

import datetime
import os
import re
import shutil
import subprocess
import sys
import tempfile
import threading
import time

from winpty import PtyProcess

ESCAPES = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b.")
ROWS, COLS = 30, 100


class Session:
    def __init__(self, argv: list[str], env: dict[str, str]) -> None:
        self.raw = ""
        self.proc = PtyProcess.spawn(argv, dimensions=(ROWS, COLS), env=env)
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self) -> None:
        while True:
            try:
                self.raw += self.proc.read(65536)
            except (EOFError, OSError):
                return

    def send(self, keys: str, expected: str, label: str) -> None:
        start = len(self.raw)
        if keys:
            self.proc.write(keys)
        self.wait(expected, label, start)

    def wait(self, expected: str, label: str, start: int = 0) -> None:
        # The console redraws only cells that changed and skips over blanks, so compare
        # without spaces.
        wanted = expected.replace(" ", "")
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            shown = re.sub(r"\s", "", ESCAPES.sub("", self.raw[start:]))
            if wanted in shown:
                print(f"ok: {label}")
                return
            time.sleep(0.05)
        raise AssertionError(f"{label}: {expected!r} not shown.\n{self.raw[start:][-3000:]!r}")

    def quit(self) -> None:
        self.proc.write("/quit\r")
        deadline = time.monotonic() + 10
        while self.proc.isalive():
            assert time.monotonic() < deadline, "Blink did not exit after /quit"
            time.sleep(0.05)
        assert self.proc.exitstatus == 0, f"exit code {self.proc.exitstatus}"


def main() -> None:
    binary = os.path.abspath(sys.argv[1])
    root = tempfile.mkdtemp(prefix="blink-console-")
    try:
        notes = os.path.join(root, "home", "notebooks", "active")
        os.makedirs(notes)
        yesterday = datetime.date.today() - datetime.timedelta(days=1)
        with open(os.path.join(notes, f"{yesterday}.md"), "w", encoding="utf-8") as fh:
            fh.write("- 09:10 chose postgres over dynamo for billing\n- [ ] send contract\n")
        env = {
            **os.environ,
            "BLINK_HOME": os.path.join(root, "home"),
            "BLINK_CACHE_DIR": os.path.join(root, "cache"),
        }
        env.pop("BLINK_INLINE", None)

        session = Session([binary], env)
        session.wait("send contract", "open tasks at launch")
        session.send("/tdoay\r", "did you mean /today?", "mistyped command")
        session.send("zebra crossing\r", "saved to today", "capture")
        session.send("?billing postgres", "over dynamo", "live search")
        session.send("\x15", "commands", "clear the search")
        session.send("/help\r", "natural gestures", "help replaces the view")
        # Copy the whole window through the real clipboard.
        session.send(
            f"\x1b[<0;1;1M\x1b[<32;50;5M\x1b[<32;{COLS};{ROWS - 5}M\x1b[<0;{COLS};{ROWS - 5}m",
            "copied",
            "drag to copy",
        )
        clip = subprocess.run(
            ["powershell", "-NoProfile", "-Command", "Get-Clipboard -Raw"],
            capture_output=True,
            timeout=60,
        ).stdout.decode("utf-8", errors="replace")
        assert "natural gestures" in clip, f"clipboard holds {clip[:300]!r}"
        session.quit()
        assert "\x1b[?1049h" in session.raw, "full screen was not entered"
        assert "\x1b[?1049l" in session.raw, "full screen was not left"

        inline = Session([binary, "--inline"], env)
        inline.wait("zebra crossing", "inline launch")
        inline.quit()
        assert "\x1b[?1049h" not in inline.raw, "--inline must stay on the normal screen"
        print("Windows console verification passed")
    finally:
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    main()

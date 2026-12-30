#!/usr/bin/env python3
"""Real PTY user-journey verification harness for Blink's interactive TUI."""

from __future__ import annotations

import argparse
import codecs
import datetime
import fcntl
import hashlib
import json
import os
import pty
import re
import select
import shutil
import struct
import subprocess
import sys
import tempfile
import termios
import time

ANSI_RE = re.compile(
    r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)"
    r"|\x1b\[[0-9;?]*[ -/]*[@-~]"
    r"|\x1b[()][A-Za-z0-9]"
    r"|\x1b[@-Z\\-_]"
)


def strip_ansi(text: str) -> str:
    cleaned = ANSI_RE.sub("", text)
    return cleaned.replace("\r\n", "\n").replace("\r", "\n")


class PtySession:
    def __init__(self, binary: str, env: dict[str, str], rows: int = 30, cols: int = 100, args: list[str] | None = None) -> None:
        self.master_fd, slave_fd = pty.openpty()
        self.proc = None
        try:
            fcntl.ioctl(slave_fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            self.proc = subprocess.Popen(
                [binary, *(args or [])],
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=slave_fd,
                env=env,
                start_new_session=True,
                close_fds=True,
            )
        except Exception:
            try:
                os.close(self.master_fd)
            except OSError:
                pass
            raise
        finally:
            try:
                os.close(slave_fd)
            except OSError:
                pass
        self.decoder = codecs.getincrementaldecoder("utf-8")(errors="replace")
        self._pending_text = ""
        self.raw_log = ""
        self.clean_log = ""

    def _append_decoded(self, decoded: str, final: bool = False) -> None:
        if not decoded and not (final and self._pending_text):
            return
        self.raw_log += decoded
        buf = self._pending_text + decoded
        if final:
            self._pending_text = ""
            self.clean_log += strip_ansi(buf)
            return

        hold_from = len(buf)
        last_osc = buf.rfind("\x1b]")
        if last_osc != -1:
            osc_tail = buf[last_osc:]
            if "\x07" not in osc_tail and "\x1b\\" not in osc_tail:
                hold_from = last_osc
        if hold_from == len(buf):
            last_esc = buf.rfind("\x1b")
            if last_esc != -1 and not ANSI_RE.match(buf[last_esc:]):
                hold_from = last_esc
        if hold_from > 0 and buf[hold_from - 1] == "\r":
            hold_from -= 1

        complete = buf[:hold_from]
        self._pending_text = buf[hold_from:]
        if complete:
            self.clean_log += strip_ansi(complete)

    def _drain(self, timeout_s: float) -> bool:
        ready, _, _ = select.select([self.master_fd], [], [], timeout_s)
        if not ready:
            return False
        try:
            chunk = os.read(self.master_fd, 65536)
        except OSError:
            return False
        if not chunk:
            self._append_decoded(self.decoder.decode(b"", final=True), final=True)
            return False
        decoded = self.decoder.decode(chunk, final=False)
        self._append_decoded(decoded, final=False)
        return True

    def mark(self) -> int:
        while self._drain(0.01):
            pass
        return len(self.clean_log)

    def send(self, data: str) -> None:
        os.write(self.master_fd, data.encode("utf-8"))

    def wait_for(self, needles: list[str], start_pos: int = 0, timeout_s: float = 5.0, label: str = "") -> str:
        deadline = time.monotonic() + timeout_s
        while True:
            slice_text = self.clean_log[start_pos:]
            if all(needle in slice_text for needle in needles):
                return slice_text
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                tail = slice_text[-2000:] if slice_text else self.clean_log[-2000:]
                raise AssertionError(
                    f"Timeout waiting for {needles!r} ({label}).\n--- PTY tail ---\n{tail}\n--- end ---"
                )
            self._drain(min(0.05, remaining))

    def wait_exit(self, timeout_s: float = 5.0) -> int:
        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            ret = self.proc.poll()
            if ret is not None:
                while self._drain(0.02):
                    pass
                self._append_decoded(self.decoder.decode(b"", final=True), final=True)
                return ret
            self._drain(0.05)
        self.proc.kill()
        raise AssertionError("Process did not exit after /quit within timeout")

    def close(self) -> None:
        try:
            os.close(self.master_fd)
        except OSError:
            pass
        if self.proc is not None and self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(timeout=2)


def make_checkbox_line(text: str, idx: int) -> str:
    ref_id = hashlib.sha1(f"pty-task-{idx}:{text}".encode("utf-8")).hexdigest()[:16]
    return f"- [ ] {text} ^{ref_id}"


def resolve_binary(repo_root: str, requested: str | None) -> str:
    if requested:
        return requested
    release_bin = os.path.join(repo_root, "target", "release", "blink")
    debug_bin = os.path.join(repo_root, "target", "debug", "blink")
    if os.path.isfile(release_bin):
        return release_bin
    if os.path.isfile(debug_bin):
        return debug_bin
    raise FileNotFoundError("No blink binary found at target/release/blink or target/debug/blink")


def find_md_containing(directory: str, needle: str) -> str | None:
    if not os.path.isdir(directory):
        return None
    for root, _, files in os.walk(directory):
        for name in files:
            if name.endswith(".md"):
                full = os.path.join(root, name)
                with open(full, "r", encoding="utf-8") as fh:
                    if needle in fh.read():
                        return full
    return None


def find_forbidden_non_md_files(notebook_dir: str) -> list[str]:
    bad: list[str] = []
    if not os.path.isdir(notebook_dir):
        return bad
    for root, _, files in os.walk(notebook_dir):
        for name in files:
            if not name.endswith(".md"):
                bad.append(os.path.join(root, name))
    return bad


def run_journeys(binary: str, inline: bool) -> dict:
    temp_root = tempfile.mkdtemp(prefix="blink-pty-audit-")
    home_dir = os.path.join(temp_root, "home")
    cache_dir = os.path.join(temp_root, "cache")
    active_dir = os.path.join(home_dir, "notebooks", "active")
    os.makedirs(active_dir, exist_ok=True)
    os.makedirs(cache_dir, exist_ok=True)

    today = datetime.date.today()
    yesterday = today - datetime.timedelta(days=1)
    y_file = os.path.join(active_dir, f"{yesterday.isoformat()}.md")
    lines = [f"# {yesterday.isoformat()}", ""]
    for i in range(1, 13):
        lines.append(make_checkbox_line(f"Overdue task {i:02d}", i))
    with open(y_file, "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")

    env = os.environ.copy()
    env["BLINK_HOME"] = home_dir
    env["BLINK_CACHE_DIR"] = cache_dir
    env.pop("BLINK_NOTEBOOK", None)
    env["TERM"] = "xterm-256color"
    env.pop("NO_COLOR", None)
    env["EDITOR"] = "true"
    env.pop("VISUAL", None)

    scenarios: list[dict] = []
    env.pop("BLINK_INLINE", None)
    session = PtySession(binary, env, args=["--inline"] if inline else [])
    try:
        t0 = time.monotonic()
        session.wait_for(["today ·"], timeout_s=5.0, label="initial composer")
        scenarios.append({"name": "startup_composer", "ok": True, "ms": round((time.monotonic() - t0) * 1000)})

        t1 = time.monotonic()
        pos = session.mark()
        session.send("/today\r")
        today_out = session.wait_for(
            ["Carryover (12)", "Overdue task 10", "(+2 more carryover", "/today all", "nav: /zoom <n>"],
            start_pos=pos,
            label="/today carryover summary",
        )
        assert "Overdue task 12" not in today_out, "Default /today should cap carryover at 10"

        pos = session.mark()
        session.send("/today all\r")
        all_out = session.wait_for(
            ["Overdue task 12", "nav: /zoom <n>"],
            start_pos=pos,
            label="/today all expansion",
        )
        assert "(+2 more carryover" not in all_out, "/today all should not truncate carryover"
        scenarios.append({"name": "today_and_today_all", "ok": True, "ms": round((time.monotonic() - t1) * 1000)})

        t2 = time.monotonic()
        pos = session.mark()
        session.send("/note Architecture\r")
        session.wait_for(["[[Architecture]]"], start_pos=pos, label="/note Architecture")

        pos = session.mark()
        session.send("/today\r")
        session.wait_for(["today ·"], start_pos=pos, label="return to /today")

        pos = session.mark()
        session.send("deploy release next week")
        session.wait_for(["date ·", "scheduled "], start_pos=pos, label="plain-note live date detection")
        pos_submit = session.mark()
        session.send("\r")
        session.wait_for(["deploy release [[20"], start_pos=pos_submit, label="plain-note scheduled capture")

        pos = session.mark()
        session.send("review today")
        session.wait_for(["scheduled "], start_pos=pos, label="live date detection before Esc")
        pos_esc = session.mark()
        session.send("\x1b")
        session.wait_for(["kept date literal"], start_pos=pos_esc, label="Esc keeps date literal")
        pos_lit = session.mark()
        session.send("\r")
        session.wait_for(["review today"], start_pos=pos_lit, label="literal note saved")
        scenarios.append({"name": "page_return_natural_dates_and_esc", "ok": True, "ms": round((time.monotonic() - t2) * 1000)})

        t3 = time.monotonic()
        pos = session.mark()
        session.send("/page Arc")
        session.wait_for(["[[Architecture]]", "open"], start_pos=pos, label="/page live auto-suggest")
        pos_open = session.mark()
        session.send("\r")
        session.wait_for(["[[Architecture]]"], start_pos=pos_open, label="/page Enter opens Architecture")
        scenarios.append({"name": "page_live_autosuggest_and_open", "ok": True, "ms": round((time.monotonic() - t3) * 1000)})

        t4 = time.monotonic()
        pos = session.mark()
        session.send("/nb\r")
        session.wait_for(["home:", "active:", "notebooks", "cache:", "active"], start_pos=pos, label="/nb dashboard")
        pos_switch = session.mark()
        session.send("work\r")
        session.wait_for(["notebook: work", "nb: work"], start_pos=pos_switch, label="switch to work notebook")

        pos_cap = session.mark()
        session.send("isolated pty work entry\r")
        session.wait_for(["isolated pty work entry"], start_pos=pos_cap, label="capture in work notebook")

        pos_back = session.mark()
        session.send("/nb active\r")
        session.wait_for(["notebook: active"], start_pos=pos_back, label="switch back to active notebook")

        session.send("/quit\r")
        exit_code = session.wait_exit(timeout_s=5.0)
        assert exit_code == 0, f"Expected exit code 0 on /quit, got {exit_code}"
        entered, left = session.raw_log.count("\x1b[?1049h"), session.raw_log.count("\x1b[?1049l")
        expected = (0, 0) if inline else (1, 1)
        assert (entered, left) == expected, f"Alternate screen enter/leave was {(entered, left)}, expected {expected}"
        assert "\x1b[3J" not in session.raw_log, "Terminal scrollback must never be erased"
        scenarios.append({"name": "notebooks_dashboard_and_switch", "ok": True, "ms": round((time.monotonic() - t4) * 1000)})

        t5 = time.monotonic()
        today_active = os.path.join(active_dir, f"{today.isoformat()}.md")
        with open(today_active, "r", encoding="utf-8") as fh:
            active_disk = fh.read()
        assert "deploy release [[20" in active_disk, "Scheduled natural-date note missing from active daily md"
        assert "review today" in active_disk, "Esc-preserved literal date note missing from active daily md"
        assert "isolated pty work entry" not in active_disk, "Work notebook note leaked into active notebook"

        work_dir = os.path.join(home_dir, "notebooks", "work")
        work_md = find_md_containing(work_dir, "isolated pty work entry")
        assert work_md is not None, "Work notebook capture missing on disk"
        with open(work_md, "r", encoding="utf-8") as fh:
            work_disk = fh.read()
        assert "workisolated" not in work_disk, "Filter buffer 'work' leaked into capture after /nb switch"
        assert " isolated pty work entry\n" in work_disk, f"Expected clean capture line in {work_md}:\n{work_disk}"
        forbidden = find_forbidden_non_md_files(active_dir) + find_forbidden_non_md_files(work_dir)
        assert not forbidden, f"Non-Markdown cache/lock files found inside notebooks/: {forbidden}"
        scenarios.append({"name": "markdown_only_and_notebook_isolation", "ok": True, "ms": round((time.monotonic() - t5) * 1000)})

        return {
            "ok": True,
            "binary": binary,
            "scenarios": scenarios,
        }
    finally:
        session.close()
        shutil.rmtree(temp_root, ignore_errors=True)


CURSOR_RE = re.compile(r"\x1b\[(\d+);\d+H\x1b\[\?25h")


def run_full_screen_journey(binary: str) -> dict:
    """Open tasks show at launch, and the input line never moves."""
    t0 = time.monotonic()
    temp_root = tempfile.mkdtemp(prefix="blink-pty-full-")
    active_dir = os.path.join(temp_root, "home", "notebooks", "active")
    os.makedirs(active_dir)
    today = datetime.date.today()
    yesterday = today - datetime.timedelta(days=1)
    with open(os.path.join(active_dir, f"{yesterday.isoformat()}.md"), "w", encoding="utf-8") as fh:
        fh.write(
            "- 09:10 chose postgres over dynamo for billing\n"
            "- [ ] send contract\n"
            f"- [ ] book flights [[{today.isoformat()}]]\n"
        )
    env = {
        **os.environ,
        "BLINK_HOME": os.path.join(temp_root, "home"),
        "BLINK_CACHE_DIR": os.path.join(temp_root, "cache"),
        "TERM": "xterm-256color",
    }
    env.pop("BLINK_NOTEBOOK", None)
    env.pop("BLINK_INLINE", None)
    # Stand-in clipboard tools, so a run never touches the real clipboard.
    bin_dir = os.path.join(temp_root, "bin")
    copied = os.path.join(temp_root, "copied.txt")
    os.makedirs(bin_dir)
    for tool in ("pbcopy", "wl-copy", "xclip"):
        path = os.path.join(bin_dir, tool)
        with open(path, "w", encoding="utf-8") as fh:
            fh.write(f'#!/bin/sh\ncat > "{copied}"\n')
        os.chmod(path, 0o755)
    env["PATH"] = bin_dir + os.pathsep + env["PATH"]
    env.setdefault("DISPLAY", ":0")
    session = PtySession(binary, env)
    try:
        session.wait_for(
            ["Scheduled (1)", "book flights", "Carryover (1)", "send contract", "Recent"],
            label="open tasks at launch",
        )
        raw_from = len(session.raw_log)
        for keys, expected in [
            ("/", "/today"),
            ("ta", "/tasks"),
            ("\x15", "/ commands"),
            ("?billing postgres", "chose postgres over dynamo"),
            ("\x15", "/ commands"),
            ("?postgers", "chose postgres over dynamo"),
            ("\x15", "/ commands"),
            ("/tdoay\r", "did you mean /today?"),
            ("a new thought\r", "saved to today"),
            ("/tasks\r", "esc exit"),
            ("/help\r", "natural gestures"),
            ("/back\r", "esc exit"),
            ("\x1b", "/ commands"),
        ]:
            pos = session.mark()
            session.send(keys)
            session.wait_for([expected], start_pos=pos, label=f"after {keys!r}")
        pos = session.mark()
        session.send("/today\r")
        session.wait_for(["a new thought"], start_pos=pos, label="today before selecting")
        row = max(int(m) for m in re.findall(r"\x1b\[(\d+);1H(?:(?!\x1b\[\d+;1H).)*?a new thought", session.raw_log))
        pos = session.mark()
        session.send(f"\x1b[<0;1;{row}M\x1b[<32;40;{row}M\x1b[<32;90;{row}M\x1b[<0;90;{row}m")
        session.wait_for(["copied"], start_pos=pos, label="drag to copy")
        with open(copied, encoding="utf-8") as fh:
            assert "a new thought" in fh.read(), "Dragging must copy the selected text"
        assert "\x1b]52;c;" in session.raw_log, "Copy must also reach the terminal's clipboard"

        rows = set(CURSOR_RE.findall(session.raw_log[raw_from:]))
        assert rows == {"28"}, f"Input line moved between rows {sorted(rows)}"

        pos = session.mark()
        os.kill(session.proc.pid, 15)
        session.wait_exit()
        assert "\x1b[?1049l" in session.raw_log, "SIGTERM must leave the alternate screen"
        return {"name": "full_screen_home_and_fixed_input", "ok": True, "ms": round((time.monotonic() - t0) * 1000)}
    finally:
        session.close()
        shutil.rmtree(temp_root, ignore_errors=True)


def write_report(report_path: str, payload: dict) -> None:
    parent = os.path.dirname(os.path.abspath(report_path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    with open(report_path, "w", encoding="utf-8") as fh:
        json.dump(payload, fh, indent=2)


def main() -> int:
    parser = argparse.ArgumentParser(description="Verify Blink interactive TUI via real PTY")
    parser.add_argument("--binary", help="Path to blink binary")
    parser.add_argument("--report", help="Optional JSON report output path")
    args = parser.parse_args()

    repo_root = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
    try:
        binary = resolve_binary(repo_root, args.binary)
        result = run_journeys(binary, inline=False)
        inline_result = run_journeys(binary, inline=True)
        result["scenarios"] += [{**s, "name": f"inline_{s['name']}"} for s in inline_result["scenarios"]]
        result["scenarios"].append(run_full_screen_journey(binary))
    except Exception as exc:
        err_payload = {"ok": False, "error": str(exc)}
        if args.report:
            write_report(args.report, err_payload)
        print(f"PTY verification failed: {exc}", file=sys.stderr)
        return 1

    if args.report:
        write_report(args.report, result)
    summary = ", ".join(f"{s['name']}({s['ms']}ms)" for s in result["scenarios"])
    print(f"PTY verification passed ({len(result['scenarios'])} scenarios): {summary}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

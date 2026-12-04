#!/usr/bin/env python3
"""Repeatable capture and interactive startup latency benchmark for Blink."""

import json
import os
import pty
import select
import shutil
import statistics
import subprocess
import sys
import tempfile
import time


def pct(vals, p):
    s = sorted(vals)
    idx = min(len(s) - 1, int(len(s) * (p / 100.0)))
    return s[idx]


def measure_cli_capture(binary, n=50):
    home = tempfile.mkdtemp(prefix="blink-bench-cap-")
    try:
        env = {**os.environ, "BLINK_HOME": home}
        for i in range(5):
            subprocess.run(
                [binary, "++", f"warmup {i}"],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=True,
            )
        times = []
        for i in range(n):
            t0 = time.perf_counter()
            subprocess.run(
                [binary, "++", f"workload capture note {i} with some text"],
                env=env,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                check=True,
            )
            times.append((time.perf_counter() - t0) * 1000.0)
        return {
            "p50_ms": round(pct(times, 50), 3),
            "p95_ms": round(pct(times, 95), 3),
            "mean_ms": round(statistics.mean(times), 3),
            "n": n,
        }
    finally:
        shutil.rmtree(home, ignore_errors=True)


def measure_interactive_startup(binary, n=30, recovery_files=0):
    times = []
    for i in range(n + 3):
        home = tempfile.mkdtemp(prefix="blink-bench-repl-")
        try:
            if recovery_files > 0:
                rdir = os.path.join(home, "state", "recovery")
                os.makedirs(rdir, exist_ok=True)
                for k in range(recovery_files):
                    with open(os.path.join(rdir, f"170000000000{k}.buf"), "w") as f:
                        f.write(
                            f"recovered line {k} alpha\nrecovered line {k} beta\n"
                        )
            env = {**os.environ, "BLINK_HOME": home}
            master_fd, slave_fd = pty.openpty()
            t0 = time.perf_counter()
            proc = subprocess.Popen(
                [binary],
                stdin=slave_fd,
                stdout=slave_fd,
                stderr=slave_fd,
                env=env,
                close_fds=True,
            )
            os.close(slave_fd)
            buf = b""
            prompt_bytes = "\u203a".encode("utf-8")
            deadline = t0 + 5.0
            first_prompt_ms = None
            while time.perf_counter() < deadline:
                r, _, _ = select.select([master_fd], [], [], 0.1)
                if r:
                    try:
                        chunk = os.read(master_fd, 4096)
                    except OSError:
                        break
                    if not chunk:
                        break
                    buf += chunk
                    if prompt_bytes in buf:
                        first_prompt_ms = (time.perf_counter() - t0) * 1000.0
                        break
            try:
                os.write(master_fd, b"/quit\n")
            except OSError:
                pass
            try:
                proc.wait(timeout=2.0)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()
            os.close(master_fd)
            if first_prompt_ms is None:
                raise RuntimeError(f"Prompt never appeared; got {buf!r}")
            if i >= 3:
                times.append(first_prompt_ms)
        finally:
            shutil.rmtree(home, ignore_errors=True)
    return {
        "p50_ms": round(pct(times, 50), 3),
        "p95_ms": round(pct(times, 95), 3),
        "mean_ms": round(statistics.mean(times), 3),
        "n": n,
    }


def measure_bench_builtin(binary):
    home = tempfile.mkdtemp(prefix="blink-bench-builtin-")
    try:
        env = {**os.environ, "BLINK_HOME": home}
        proc = subprocess.run(
            [binary, "bench", "--json"],
            env=env,
            capture_output=True,
            text=True,
        )
        if proc.returncode != 0:
            return {"skipped": proc.stderr.strip() or f"exit {proc.returncode}"}
        dec = json.JSONDecoder()
        report, _ = dec.raw_decode(proc.stdout.lstrip())
        return report
    finally:
        shutil.rmtree(home, ignore_errors=True)


def main():
    binary = os.path.abspath(sys.argv[1] if len(sys.argv) > 1 else "target/release/blink")
    results = {
        "binary": binary,
        "binary_bytes": os.path.getsize(binary),
        "builtin_bench": measure_bench_builtin(binary),
        "cli_capture_e2e": measure_cli_capture(binary, 50),
        "interactive_startup_clean": measure_interactive_startup(binary, 30, recovery_files=0),
        "interactive_startup_with_5_recovery": measure_interactive_startup(
            binary, 15, recovery_files=5
        ),
    }
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()

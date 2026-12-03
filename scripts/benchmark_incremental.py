"""Measure a bounded period report and one append to a large Codex log."""

import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def main() -> None:
    binary = Path(sys.argv[1]).resolve()
    fixtures = Path(__file__).resolve().parents[1] / "tests/fixtures"
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        projects = root / "projects"
        projects.mkdir()
        entry = json.loads((fixtures / "claude/api/api.jsonl").read_text())
        with (projects / "log.jsonl").open("w") as output:
            for year in (2024, 2026):
                entry.update(requestId=str(year), timestamp=f"{year}-01-01T12:00:00Z")
                print(json.dumps(entry), file=output)
        sessions = root / "codex/sessions"
        sessions.mkdir(parents=True)
        session = sessions / "log.jsonl"
        context = (fixtures / "codex/synthetic-codex-session.jsonl").read_bytes()
        padding = json.dumps({"type": "response_item", "payload": "x" * 4096}).encode() + b"\n"
        with session.open("wb") as output:
            for _ in range(8192):
                output.write(padding)
            output.write(context)
        env = {**os.environ, "CODEX_HOME": str(sessions.parent)}

        def elapsed(*args: str) -> float:
            start = time.perf_counter()
            subprocess.run(
                [binary, "--db", root / "db", "--data-dir", projects, "--columns", "total", *args],
                env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, check=True,
            )
            return (time.perf_counter() - start) * 1000

        elapsed()
        sparse = [elapsed("--provider", "claude", "-5", "--limit", "12") for _ in range(7)]
        appends = []
        for i in range(7):
            with session.open("ab") as output:
                event = json.loads(context.splitlines()[-1])
                event["timestamp"] = f"2026-05-24T00:42:0{i}Z"
                output.write(json.dumps(event).encode() + b"\n")
            appends.append(elapsed("--provider", "codex"))
        print(f"Two-year history, 12 five-minute buckets: {statistics.median(sparse):.1f} ms")
        print(f"One append to {session.stat().st_size / 2**20:.1f} MiB: {statistics.median(appends):.1f} ms")


if __name__ == "__main__":
    main()

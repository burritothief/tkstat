"""Run an offline report with the binary extracted from a release archive."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def main() -> None:
    archive, = Path(sys.argv[1]).iterdir()
    fixture = Path(__file__).resolve().parents[1] / "tests/fixtures/claude/api"
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        shutil.unpack_archive(archive, root)
        binary = root / ("tkstat.exe" if os.name == "nt" else "tkstat")
        subprocess.run([binary, "--version"], check=True)
        output = subprocess.check_output([
            binary, "--provider", "claude", "--data-dir", fixture,
            "--db", root / "usage.db", "--utc", "--json",
        ])
        row, = json.loads(output)
        if (row["request_count"], row["total_tokens"]) != (1, 36) or row["cost_usd"] <= 0:
            raise ValueError(f"unexpected offline report: {row}")


if __name__ == "__main__":
    main()

"""Run Hanji's GPUI test workload in fresh, optimized processes on macOS."""

from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import platform
import statistics
import subprocess
import tempfile
from pathlib import Path

from fixtures import generate

TEST = "integration_tests::benchmark::editor_workflow"
PREFIX = "HANJI_BENCH "
METRICS = ("init_ns", "new_ns", "open_ns", "typing_ns", "scroll_ns",
           "empty_bytes", "open_bytes", "peak_bytes")


def build():
    messages = subprocess.check_output([
        "cargo", "test", "--release", "--locked", "-p", "hanji",
        "--no-run", "--message-format=json-render-diagnostics",
    ], text=True)
    for line in messages.splitlines():
        msg = json.loads(line)
        if (msg["reason"] == "compiler-artifact" and msg["target"]["name"] == "hanji"
                and msg["profile"]["test"] and msg["executable"]):
            return msg["executable"]
    raise RuntimeError("The Hanji test executable was not built")


def measure(executable, path):
    output = subprocess.check_output(
        [executable, TEST, "--exact", "--ignored", "--nocapture"],
        env={**os.environ, "HANJI_BENCHMARK_FILE": str(path)}, text=True, timeout=120,
    )
    records = [line for line in output.splitlines() if line.startswith(PREFIX)]
    if len(records) != 1:
        raise RuntimeError(f"Expected one result from {TEST}, received {len(records)}")
    return json.loads(records[0][len(PREFIX):])


def summarize(samples):
    summary = {}
    for key in METRICS:
        values = []
        for record in samples:
            value = record[key]
            values.extend(value if isinstance(value, list) else [value])
        if not values or not all(isinstance(v, int) and v > 0 for v in values):
            raise ValueError(f"Empty or invalid measurements for {key}")
        values.sort()
        summary[key] = {
            "count": len(values),
            "median": statistics.median(values),
            "p95": values[math.ceil(len(values) * 0.95) - 1],
            "max": values[-1],
        }
    return summary


def report(results):
    lines = [
        "## Hanji GPUI benchmarks", "",
        "Times in ms, test-process footprint in MiB. Medians unless marked p95.",
        "The test platform excludes native app launch, Metal and display timing.", "",
        "| Fixture | Init | New | Open | Input p95 | Scroll update p95 | Empty | Opened | Peak |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |",
    ]
    for name, result in results.items():
        stats = result["summary"]
        row = [name]
        for key in METRICS:
            values = stats[key]
            if key.endswith("_ns"):
                stat = "p95" if key in ("typing_ns", "scroll_ns") else "median"
                row.append(f"{values[stat] / 1e6:.2f}")
            else:
                row.append(f"{values['median'] / 2**20:.2f}")
        lines.append("| " + " | ".join(row) + " |")
    return "\n".join(lines) + "\n"


def run(args):
    executable = build()
    results = {}
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp) / "fixtures"
        if args.input:
            folder.mkdir()
            (folder / "custom.md").write_bytes(args.input.read_bytes())
        else:
            generate(folder)
        for path in sorted(folder.glob("*.md")):
            data = path.read_bytes()
            print(f"Measuring {path.stem} ({len(data)} bytes)", flush=True)
            for _ in range(args.warmups):
                measure(executable, path)
            samples = [measure(executable, path) for _ in range(args.runs)]
            lines = data.count(b"\n") + 1
            if path.read_bytes() != data or any(
                s["bytes"] != len(data) or s["lines"] != lines
                or len(s["typing_ns"]) != 20 or len(s["scroll_ns"]) != 32
                for s in samples
            ):
                raise RuntimeError("Fixture or measured interaction counts changed during the run")
            results[path.stem] = {
                "sha256": hashlib.sha256(data).hexdigest(),
                "summary": summarize(samples), "samples": samples,
            }

    metadata = {
        "schema": 1, "profile": "release", "platform": "GPUI test",
        "macos": platform.mac_ver()[0], "arch": platform.machine(),
        "revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "rustc": subprocess.check_output(["rustc", "--version"], text=True).strip(),
        "warmups": args.warmups, "runs": args.runs,
    }
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "results.json").write_text(
        json.dumps({"metadata": metadata, "fixtures": results}, indent=2) + "\n",
        encoding="utf-8",
    )
    table = report(results)
    (args.output / "summary.md").write_text(table, encoding="utf-8")
    print(table)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--input", type=Path, help="Use one local Markdown file instead of the suite")
    parser.add_argument("--output", type=Path, default=Path("target/benchmarks"))
    parser.add_argument("--warmups", type=int, default=4)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    if platform.system() != "Darwin":
        parser.error("The footprint probe requires macOS")
    if args.runs < 1 or args.warmups < 0:
        parser.error("Use at least one run and nonnegative warmups")
    run(args)

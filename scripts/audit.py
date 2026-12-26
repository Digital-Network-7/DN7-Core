"""Offline check of the current workspace. CI refreshes RustSec separately."""

import json
from pathlib import Path
import subprocess
import sys

CHECKS = ("advisories", "licenses", "sources")
CONFIG = Path(__file__).resolve().with_name("deny.toml")
VERSION = "0.22.3"


def frozen_timestamp(fields):
    """Only the pinned, unpublished V1 timestamp implementation may use chrono."""
    advisory = fields.get("advisory", {})
    graphs = fields.get("graphs", [])
    if (fields["code"] != "unmaintained" or advisory.get("id") != "RUSTSEC-2026-0543"
            or advisory.get("informational") != "unmaintained" or len(graphs) != 1):
        return False
    root = graphs[0]
    parents = root.get("parents", [])
    return (root.get("Krate") == {"name": "chrono", "version": "0.4.46"}
            and len(parents) == 1
            and parents[0].get("Krate") == {"name": "dn7-types", "version": "0.1.0"})


def check_report(lines):
    summary = None
    warnings = 0
    passed = True
    for line in lines:
        entry = json.loads(line)
        fields = entry["fields"]
        if entry["type"] == "summary":
            if summary is not None:
                return False
            summary = fields
        elif entry["type"] == "diagnostic":
            if fields["severity"] not in ("error", "warning"):
                continue
            # Keep the finding visible. A new parent, package, version or
            # advisory must fail, including other notices against chrono.
            if fields["severity"] == "warning" and "advisory" in fields:
                warnings += 1
            if fields["severity"] == "warning" and frozen_timestamp(fields):
                print("Warning: RUSTSEC-2026-0543 affects chrono 0.4.46 via frozen dn7-types V1.")
                continue
            print(fields["severity"], fields["code"], fields["message"],
                  fields.get("advisory", {}).get("id", ""))
            if fields["severity"] == "error" or fields["code"] == "unmaintained":
                passed = False
    if not summary or any(summary[k]["errors"] != 0 for k in CHECKS):
        return False
    # If a newer report format ever omits a finding, stop for review.
    if summary["advisories"]["warnings"] > warnings:
        return False
    for key in CHECKS:
        print(key, "warnings", summary[key]["warnings"])
    return passed


def main():
    if sys.argv[1:] == ["--version"]:
        print(VERSION)
        return
    if sys.argv[1:]:
        sys.exit("Usage: python3 -B scripts/audit.py [--version]")
    if subprocess.check_output(["cargo", "deny", "--version"], text=True).strip() != "cargo-deny " + VERSION:
        sys.exit("Use the pinned cargo-deny " + VERSION)
    # Never turn a scanner failure into success. The severity override
    # applies only to maintenance notices, which are checked one by one.
    scan = subprocess.run(
        ["cargo", "deny", "--workspace", "--all-features", "--frozen", "--config", str(CONFIG),
         "--format", "json", "check", "-W", "unmaintained", *CHECKS],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=False,
    )
    try:
        passed = check_report(scan.stdout.splitlines())
    except (ValueError, KeyError, TypeError, AttributeError):
        sys.exit("Unrecognized cargo-deny report. Check the tool, lock file and cached advisory database.")
    if scan.returncode or not passed:
        sys.exit("Dependency check failed. Run cargo deny --frozen check with the shared policy for details.")


if __name__ == "__main__":
    main()

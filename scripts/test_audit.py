"""Regression tests for the only V1 maintenance warning."""

import contextlib
import io
import json
import unittest

import audit


class Audit(unittest.TestCase):
    def setUp(self):
        self.parent = {"Krate": {"name": "dn7-types", "version": "0.1.0"}}
        self.root = {"Krate": {"name": "chrono", "version": "0.4.46"}, "parents": [self.parent]}
        self.diagnostic = {
            "code": "unmaintained", "severity": "warning", "message": "unmaintained",
            "advisory": {"id": "RUSTSEC-2026-0543", "informational": "unmaintained"},
            "graphs": [self.root],
        }
        self.summary = {k: {"warnings": 0, "errors": 0} for k in audit.CHECKS}
        self.summary["advisories"]["warnings"] = 1

    def check(self):
        report = [json.dumps({"type": "diagnostic", "fields": self.diagnostic}),
                  json.dumps({"type": "summary", "fields": self.summary})]
        with contextlib.redirect_stdout(io.StringIO()):
            return audit.check_report(report)

    def test_only_frozen_parent(self):
        self.assertTrue(self.check())
        self.root["parents"].append({"Krate": {"name": "new-parent", "version": "1"}})
        self.assertFalse(self.check())

    def test_new_version_or_advisory(self):
        self.root["Krate"]["version"] = "0.4.47"
        self.assertFalse(self.check())
        self.root["Krate"]["version"] = "0.4.46"
        self.diagnostic["advisory"]["id"] = "other"
        self.assertFalse(self.check())

    def test_never_waive_an_error_or_incomplete_report(self):
        self.diagnostic["severity"] = "error"
        self.assertFalse(self.check())
        self.diagnostic["severity"] = "warning"
        self.summary["licenses"]["errors"] = 1
        self.assertFalse(self.check())
        self.assertFalse(audit.check_report([]))
        self.summary["licenses"]["errors"] = 0
        self.summary["advisories"]["warnings"] = 2
        self.assertFalse(self.check())


if __name__ == "__main__":
    unittest.main()

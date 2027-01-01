#!/usr/bin/env python3
"""Smoke tests for the release metadata tools."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


class ReleaseToolTests(unittest.TestCase):
    def test_sbom_contains_workspace_and_dependencies(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "sbom.json"
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "tools" / "release" / "sbom.py"),
                    "--commit",
                    "testcommit",
                    "--timestamp",
                    "2027-01-01T00:00:00Z",
                    "--output",
                    str(output),
                ],
                check=True,
                cwd=ROOT,
            )
            bom = json.loads(output.read_text())
            self.assertEqual(bom["bomFormat"], "CycloneDX")
            self.assertEqual(bom["specVersion"], "1.5")
            self.assertEqual(
                bom["metadata"]["properties"],
                [{"name": "openraid:commit", "value": "testcommit"}],
            )
            names = {component["name"] for component in bom["components"]}
            for expected in (
                "openraid-core",
                "openraid-sim",
                "openraid-control",
                "openraid-maintenance",
                "serde_json",
            ):
                self.assertIn(expected, names)
            core = next(
                component
                for component in bom["components"]
                if component["name"] == "openraid-core"
            )
            self.assertEqual(core["licenses"], [{"id": "Apache-2.0"}])
            self.assertEqual(
                core["properties"],
                [{"name": "openraid:workspace", "value": "true"}],
            )

    def test_checksums_generate_verify_and_detect_tampering(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "artifact.bin").write_bytes(b"alpha")
            (root / "nested").mkdir()
            (root / "nested" / "text.txt").write_text("beta\n")
            manifest = root / "SHASUMS256.txt"
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "tools" / "release" / "checksums.py"),
                    "--dir",
                    str(root),
                    "--output",
                    str(manifest),
                ],
                check=True,
            )
            lines = manifest.read_text().splitlines()
            self.assertEqual(len(lines), 2)
            self.assertTrue(any(line.endswith("  artifact.bin") for line in lines))
            self.assertTrue(any(line.endswith("  nested/text.txt") for line in lines))
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "tools" / "release" / "checksums.py"),
                    "--dir",
                    str(root),
                    "--output",
                    str(manifest),
                    "--verify",
                ],
                check=True,
            )
            (root / "artifact.bin").write_bytes(b"tampered")
            failed = subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "tools" / "release" / "checksums.py"),
                    "--dir",
                    str(root),
                    "--output",
                    str(manifest),
                    "--verify",
                ],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(failed.returncode, 0)
            self.assertIn("mismatch: artifact.bin", failed.stderr)


if __name__ == "__main__":
    unittest.main()

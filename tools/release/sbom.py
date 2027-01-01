#!/usr/bin/env python3
"""Generate a CycloneDX 1.5 SBOM for the OpenRAID workspace."""

from __future__ import annotations

import argparse
import datetime
import json
import os
import subprocess
from pathlib import Path


def git_commit(root: Path) -> str:
    try:
        return subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True
        ).strip()
    except Exception:
        return "unknown"


def timestamp(value: str | None) -> str:
    if value:
        return value
    epoch = os.environ.get("SOURCE_DATE_EPOCH")
    if epoch:
        moment = datetime.datetime.fromtimestamp(
            int(epoch), tz=datetime.timezone.utc
        )
    else:
        moment = datetime.datetime.now(datetime.timezone.utc)
    return moment.strftime("%Y-%m-%dT%H:%M:%SZ")


def licenses(expression: str | None) -> list[dict]:
    expression = (expression or "").strip()
    if not expression:
        return []
    if any(character in expression for character in " ()|&"):
        return [{"expression": expression}]
    return [{"id": expression}]


def generate(root: Path, commit: str, timestamp_value: str) -> dict:
    metadata = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--format-version",
                "1",
                "--locked",
                "--all-features",
            ],
            cwd=root,
            text=True,
        )
    )
    packages = sorted(
        metadata["packages"], key=lambda package: (package["name"], package["version"])
    )
    components = []
    version = "0.0.0"
    for package in packages:
        workspace = not package.get("source")
        if workspace:
            version = package["version"]
        component = {
            "type": "library",
            "bom-ref": f"pkg:cargo/{package['name']}@{package['version']}",
            "name": package["name"],
            "version": package["version"],
            "purl": f"pkg:cargo/{package['name']}@{package['version']}",
        }
        component_licenses = licenses(package.get("license"))
        if component_licenses:
            component["licenses"] = component_licenses
        properties = [
            {
                "name": "openraid:workspace",
                "value": "true" if workspace else "false",
            }
        ]
        if package.get("source"):
            properties.append(
                {"name": "openraid:source", "value": package["source"]}
            )
        component["properties"] = properties
        components.append(component)
    return {
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "timestamp": timestamp_value,
            "tools": {
                "components": [
                    {
                        "type": "application",
                        "name": "openraid-sbom",
                        "version": "1.0.0",
                    }
                ]
            },
            "component": {
                "type": "application",
                "bom-ref": f"pkg:cargo/openraid@{version}",
                "name": "openraid",
                "version": version,
                "licenses": [{"id": "Apache-2.0"}],
            },
            "properties": [{"name": "openraid:commit", "value": commit}],
        },
        "components": components,
    }


def main() -> int:
    root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--commit", default=None)
    parser.add_argument("--timestamp", default=None)
    parser.add_argument(
        "--output", type=Path, default=root / "dist" / "openraid-sbom.cdx.json"
    )
    args = parser.parse_args()
    commit = args.commit or git_commit(root)
    bom = generate(root, commit, timestamp(args.timestamp))
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(bom, indent=2) + "\n")
    print(f"wrote {args.output} ({len(bom['components'])} components, commit {commit})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

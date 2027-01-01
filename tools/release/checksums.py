#!/usr/bin/env python3
"""Generate or verify SHA-256 checksum manifests for release artifacts."""

from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path


def digest(path: Path) -> str:
    hasher = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            hasher.update(chunk)
    return hasher.hexdigest()


def artifact_files(directory: Path, output: Path) -> list[Path]:
    return sorted(
        path
        for path in directory.rglob("*")
        if path.is_file() and path.resolve() != output.resolve()
    )


def generate(directory: Path, output: Path) -> int:
    lines = []
    for path in artifact_files(directory, output):
        lines.append(f"{digest(path)}  {path.relative_to(directory).as_posix()}")
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text("\n".join(lines) + ("\n" if lines else ""))
    print(f"wrote {output} ({len(lines)} artifacts)")
    return 0


def verify(directory: Path, checksum_file: Path) -> int:
    failures = []
    count = 0
    for raw_line in checksum_file.read_text().splitlines():
        line = raw_line.strip()
        if not line:
            continue
        parts = line.split("  ", 1)
        if len(parts) != 2 or len(parts[0]) != 64:
            failures.append(f"malformed line: {raw_line!r}")
            continue
        expected, name = parts
        path = directory / name
        if not path.is_file():
            failures.append(f"missing: {name}")
            continue
        actual = digest(path)
        if actual != expected:
            failures.append(f"mismatch: {name}")
        count += 1
    if failures:
        for failure in failures:
            print(failure, file=sys.stderr)
        return 1
    print(f"verified {count} artifacts in {directory}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dir", type=Path, default=Path("dist"))
    parser.add_argument("--output", type=Path, default=None)
    parser.add_argument("--verify", action="store_true")
    args = parser.parse_args()
    directory = args.dir
    output = args.output or (directory / "SHASUMS256.txt")
    if args.verify:
        return verify(directory, output)
    return generate(directory, output)


if __name__ == "__main__":
    raise SystemExit(main())

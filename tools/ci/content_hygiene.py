#!/usr/bin/env python3
"""OpenRAID repository content-hygiene gate.

This check runs on every tracked and untracked (non-ignored) file in the
repository. It rejects:

* executable or other binary content, except the small fuzz seed fixtures
  under ``fuzz/corpus/*/seed.bin``;
* credential-like material (private key markers, common token formats,
  private IPv4 addresses, user home paths, removable-volume mount paths);
* files that by name or suffix normally hold secrets or local environment
  configuration.

It is deliberately generic so the public repository never has to embed a list
of private names or lab identifiers. The goal is to stop accidental private
data and third-party binaries before they are committed or packaged.
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

EXECUTABLE_SUFFIXES = {
    ".app",
    ".bin",
    ".dll",
    ".dmg",
    ".dylib",
    ".exe",
    ".jks",
    ".kext",
    ".msi",
    ".o",
    ".p12",
    ".pem",
    ".pkg",
    ".so",
    ".sys",
}

PRIVATE_NAME_RE = re.compile(
    r"(?i)(?:^|/)"
    r"(?:id_rsa|id_ed25519|id_ecdsa|known_hosts|\.netrc|\.npmrc|\.pypirc|"
    r".*\.(?:key|pfx|mobileprovision|keystore|jks|p12|pem)|\.env(?:\..+)?)$"
)
PUBLIC_ENV_NAMES = {".env.example", ".env.sample", ".env.template"}

BINARY_SEED_RE = re.compile(r"^fuzz/corpus/[^/]+/seed\.bin$")

EXECUTABLE_MAGIC = (
    b"\x7fELF",
    b"MZ",
    b"\xfe\xed\xfa\xce",
    b"\xce\xfa\xed\xfe",
    b"\xfe\xed\xfa\xcf",
    b"\xcf\xfa\xed\xfe",
    b"\xca\xfe\xba\xbe",
    b"!<arch>\n",
)

# Built from pieces so this scanner does not flag its own pattern text.
PRIVATE_CONTENT_RULES = [
    (
        "absolute user home or removable-volume path",
        re.compile(
            r"(?:"
            + "/"
            + r"(?:Users|home)/[A-Za-z0-9._-]+/"
            + r"|[A-Za-z]:\\"
            + r"Users\\[A-Za-z0-9._-]+\\"
            + r"|/"
            + r"Vol"
            + r"umes/"
            + r")"
        ),
    ),
    (
        "private key marker",
        re.compile(
            r"-----BEGIN "
            + r"[A-Z0-9 ]*PRIVATE "
            + r"KEY-----"
        ),
    ),
    (
        "common credential token",
        re.compile(
            r"\b(?:gh"
            + r"[pousr]_[A-Za-z0-9]{20,}|github_"
            + r"pat_[A-Za-z0-9_]{20,}|AK"
            + r"IA[0-9A-Z]{16}|xo"
            + r"x[baprs]-[A-Za-z0-9-]{10,})\b"
        ),
    ),
    (
        "private IPv4 address",
        re.compile(
            r"\b(?:10\.(?:[0-9]{1,3}\.){2}[0-9]{1,3}"
            r"|192\.168\.[0-9]{1,3}\.[0-9]{1,3}"
            r"|172\.(?:1[6-9]|2[0-9]|3[01])\.[0-9]{1,3}\.[0-9]{1,3})\b"
        ),
    ),
]

MAX_TEXT_SCAN_BYTES = 8 * 1024 * 1024


def repository_files(root: Path) -> list[str]:
    output = subprocess.check_output(
        [
            "git",
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
        cwd=root,
    )
    return sorted(
        name.decode("utf-8", errors="surrogateescape")
        for name in output.split(b"\0")
        if name
    )


def line_number(text: str, offset: int) -> int:
    return text.count("\n", 0, offset) + 1


def scan(root: Path, names: list[str]) -> list[str]:
    problems: list[str] = []
    for name in names:
        path = root / name
        if not path.exists():
            continue
        if path.is_symlink():
            problems.append(f"{name}: symlinks are not allowed in the repository")
            continue
        if not path.is_file():
            continue

        lower_name = path.name.lower()
        if lower_name.startswith(".env") and lower_name not in PUBLIC_ENV_NAMES:
            problems.append(f"{name}: environment file may contain private configuration")
        if (
            PRIVATE_NAME_RE.search(name)
            and not lower_name.startswith(".env")
            and lower_name not in PUBLIC_ENV_NAMES
        ):
            problems.append(f"{name}: file name matches a private material pattern")
        suffix = path.suffix.lower()
        if suffix in EXECUTABLE_SUFFIXES and not BINARY_SEED_RE.match(name):
            problems.append(f"{name}: executable or binary suffix is not allowed")

        data = path.read_bytes()
        if data.startswith(EXECUTABLE_MAGIC):
            problems.append(f"{name}: executable binary magic is not allowed")
            continue
        if b"\x00" in data[:8192]:
            if BINARY_SEED_RE.match(name) and len(data) <= 8192:
                continue
            problems.append(
                f"{name}: binary content outside documented fuzz seed fixtures"
            )
            continue

        if len(data) > MAX_TEXT_SCAN_BYTES:
            problems.append(f"{name}: text file exceeds scan limit")
            continue
        text = data.decode("utf-8", errors="replace")
        for description, pattern in PRIVATE_CONTENT_RULES:
            match = pattern.search(text)
            if match:
                problems.append(
                    f"{name}:{line_number(text, match.start())}: {description}"
                )
    return problems


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--root",
        type=Path,
        default=Path(__file__).resolve().parents[2],
        help="repository root (default: inferred from this script)",
    )
    args = parser.parse_args()
    root = args.root.resolve()
    names = repository_files(root)
    problems = scan(root, names)
    if problems:
        print(f"content hygiene: {len(problems)} problem(s)", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    print(f"content hygiene: clean ({len(names)} files)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

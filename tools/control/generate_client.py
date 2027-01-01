#!/usr/bin/env python3
"""Generate the Python control client stub from control-v1.json."""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path


def render(schema: dict) -> str:
    lines: list[str] = []
    lines.append('"""Generated OpenRAID control API client stub. Do not edit by hand."""')
    lines.append("")
    lines.append("import json")
    lines.append("import socket")
    lines.append("")
    lines.append(f'PROTOCOL = "{schema["protocol"]}"')
    lines.append(f'API_MAJOR = {schema["api_major"]}')
    lines.append(f'API_MINOR = {schema["api_minor"]}')
    lines.append(f'JOB_KINDS = {schema["job_kinds"]!r}')
    lines.append(f'ERROR_CODES = {schema["error_codes"]!r}')
    lines.append("MAX_FRAME_BYTES = 1024 * 1024")
    lines.append("")
    lines.append("")
    lines.append("class ControlClientError(Exception):")
    lines.append("    pass")
    lines.append("")
    lines.append("")
    lines.append("def encode_frame(payload: str) -> bytes:")
    lines.append('    data = payload.encode("utf-8")')
    lines.append("    if not data or len(data) > MAX_FRAME_BYTES:")
    lines.append('        raise ControlClientError("invalid frame length")')
    lines.append("    return len(data).to_bytes(4, \"little\") + data")
    lines.append("")
    lines.append("")
    lines.append("def _read_exact(reader, length: int) -> bytes:")
    lines.append("    chunks = []")
    lines.append("    remaining = length")
    lines.append("    while remaining:")
    lines.append("        chunk = reader.read(remaining)")
    lines.append("        if not chunk:")
    lines.append('            raise ControlClientError("truncated frame")')
    lines.append("        chunks.append(chunk)")
    lines.append("        remaining -= len(chunk)")
    lines.append('    return b"".join(chunks)')
    lines.append("")
    lines.append("")
    lines.append("def read_frame(reader) -> str:")
    lines.append("    header = _read_exact(reader, 4)")
    lines.append("    length = int.from_bytes(header, \"little\")")
    lines.append("    if length == 0 or length > MAX_FRAME_BYTES:")
    lines.append('        raise ControlClientError("invalid frame length")')
    lines.append("    return _read_exact(reader, length).decode(\"utf-8\")")
    lines.append("")
    lines.append("")
    lines.append("class UnixSocketTransport:")
    lines.append('    """Framed JSON over a Unix-domain socket (Linux/macOS)."""')
    lines.append("")
    lines.append("    def __init__(self, path: str):")
    lines.append("        self.path = path")
    lines.append("        self._socket = None")
    lines.append("")
    lines.append("    def close(self) -> None:")
    lines.append("        if self._socket is not None:")
    lines.append("            self._socket.close()")
    lines.append("            self._socket = None")
    lines.append("")
    lines.append("    def exchange(self, request_json: str) -> str:")
    lines.append("        if self._socket is None:")
    lines.append("            self._socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)")
    lines.append("            self._socket.connect(self.path)")
    lines.append("        self._socket.sendall(encode_frame(request_json))")
    lines.append("        reader = self._socket.makefile(\"rb\")")
    lines.append("        try:")
    lines.append("            return read_frame(reader)")
    lines.append("        finally:")
    lines.append("            reader.close()")
    lines.append("")
    lines.append("")
    lines.append("class Client:")
    lines.append('    """Typed method wrappers over a transport with exchange(request_json) -> str."""')
    lines.append("")
    lines.append("    def __init__(self, transport):")
    lines.append("        self._transport = transport")
    lines.append("        self._next_id = 1")
    lines.append("")
    lines.append("    def call(self, method_type: str, **fields):")
    lines.append("        request_id = self._next_id")
    lines.append("        self._next_id += 1")
    lines.append("        request = {")
    lines.append('            "id": request_id,')
    lines.append('            "api": {"major": API_MAJOR, "minor": API_MINOR},')
    lines.append('            "method": {"type": method_type, **fields},')
    lines.append("        }")
    lines.append(
        '        response = json.loads(self._transport.exchange(json.dumps(request, separators=(",", ":"))))'
    )
    lines.append('        if response.get("id") != request_id:')
    lines.append('            raise ControlClientError("response id mismatch")')
    lines.append('        return response.get("result") if response.get("ok") else response')
    lines.append("")
    for method in schema["methods"]:
        name = method["name"]
        fields = method["fields"]
        lines.append(f"    def {name}(self, *, " if fields else f"    def {name}(self")
        if fields:
            arguments = []
            for field in fields:
                default = " = None" if field.get("optional") else ""
                arguments.append(f'{field["name"]}: {field["type"]}{default}')
            lines[-1] += ", ".join(arguments) + "):"
        else:
            lines[-1] += "):"
        if fields:
            assignments = ", ".join(
                f'{field["name"]}={field["name"]}' for field in fields
            )
            lines.append(f'        return self.call("{name}", {assignments})')
        else:
            lines.append(f'        return self.call("{name}")')
        lines.append("")
    lines.append("")
    lines.append("__all__ = [")
    lines.append('    "Client",')
    lines.append('    "ControlClientError",')
    lines.append('    "UnixSocketTransport",')
    lines.append('    "encode_frame",')
    lines.append('    "read_frame",')
    lines.append('    "PROTOCOL",')
    lines.append('    "API_MAJOR",')
    lines.append('    "API_MINOR",')
    lines.append('    "JOB_KINDS",')
    lines.append('    "ERROR_CODES",')
    lines.append("]")
    lines.append("")
    return "\n".join(lines)


def main() -> int:
    root = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--schema",
        type=Path,
        default=root / "crates" / "openraid-control" / "schema" / "control-v1.json",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=root / "clients" / "python" / "openraid_control.py",
    )
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    schema = json.loads(args.schema.read_text())
    rendered = render(schema)
    if args.check:
        current = args.output.read_text() if args.output.exists() else ""
        if current != rendered:
            print("generated client is out of date", file=sys.stderr)
            return 1
        print(f"generated client is up to date: {args.output}")
        return 0
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(rendered)
    print(f"wrote {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

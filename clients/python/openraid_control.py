"""Generated OpenRAID control API client stub. Do not edit by hand."""

import json
import socket

PROTOCOL = "openraid-control"
API_MAJOR = 1
API_MINOR = 0
JOB_KINDS = ['scrub', 'rebuild', 'certify', 'zero', 'quick_zero']
ERROR_CODES = ['invalid_request', 'unsupported_version', 'invalid_argument', 'not_found', 'conflict', 'invalid_state', 'throttle_exceeded', 'resource_exhausted', 'unsupported', 'internal']
MAX_FRAME_BYTES = 1024 * 1024


class ControlClientError(Exception):
    pass


def encode_frame(payload: str) -> bytes:
    data = payload.encode("utf-8")
    if not data or len(data) > MAX_FRAME_BYTES:
        raise ControlClientError("invalid frame length")
    return len(data).to_bytes(4, "little") + data


def _read_exact(reader, length: int) -> bytes:
    chunks = []
    remaining = length
    while remaining:
        chunk = reader.read(remaining)
        if not chunk:
            raise ControlClientError("truncated frame")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def read_frame(reader) -> str:
    header = _read_exact(reader, 4)
    length = int.from_bytes(header, "little")
    if length == 0 or length > MAX_FRAME_BYTES:
        raise ControlClientError("invalid frame length")
    return _read_exact(reader, length).decode("utf-8")


class UnixSocketTransport:
    """Framed JSON over a Unix-domain socket (Linux/macOS)."""

    def __init__(self, path: str):
        self.path = path
        self._socket = None

    def close(self) -> None:
        if self._socket is not None:
            self._socket.close()
            self._socket = None

    def exchange(self, request_json: str) -> str:
        if self._socket is None:
            self._socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self._socket.connect(self.path)
        self._socket.sendall(encode_frame(request_json))
        reader = self._socket.makefile("rb")
        try:
            return read_frame(reader)
        finally:
            reader.close()


class Client:
    """Typed method wrappers over a transport with exchange(request_json) -> str."""

    def __init__(self, transport):
        self._transport = transport
        self._next_id = 1

    def call(self, method_type: str, **fields):
        request_id = self._next_id
        self._next_id += 1
        request = {
            "id": request_id,
            "api": {"major": API_MAJOR, "minor": API_MINOR},
            "method": {"type": method_type, **fields},
        }
        response = json.loads(self._transport.exchange(json.dumps(request, separators=(",", ":"))))
        if response.get("id") != request_id:
            raise ControlClientError("response id mismatch")
        return response.get("result") if response.get("ok") else response

    def capabilities(self):
        return self.call("capabilities")

    def create_job(self, *, array_uuid: str, kind: str, total_units: int, throttle: dict | None = None, now_ms: int):
        return self.call("create_job", array_uuid=array_uuid, kind=kind, total_units=total_units, throttle=throttle, now_ms=now_ms)

    def get_job(self, *, job: int):
        return self.call("get_job", job=job)

    def list_jobs(self):
        return self.call("list_jobs")

    def start_job(self, *, job: int, now_ms: int):
        return self.call("start_job", job=job, now_ms=now_ms)

    def pause_job(self, *, job: int, now_ms: int):
        return self.call("pause_job", job=job, now_ms=now_ms)

    def resume_job(self, *, job: int, now_ms: int):
        return self.call("resume_job", job=job, now_ms=now_ms)

    def cancel_job(self, *, job: int, now_ms: int):
        return self.call("cancel_job", job=job, now_ms=now_ms)

    def fail_job(self, *, job: int, reason: str, now_ms: int):
        return self.call("fail_job", job=job, reason=reason, now_ms=now_ms)

    def report_progress(self, *, job: int, completed_units: int, now_ms: int):
        return self.call("report_progress", job=job, completed_units=completed_units, now_ms=now_ms)

    def available_budget(self, *, job: int, now_ms: int):
        return self.call("available_budget", job=job, now_ms=now_ms)

    def list_events(self, *, after_sequence: int, limit: int | None = None):
        return self.call("list_events", after_sequence=after_sequence, limit=limit)


__all__ = [
    "Client",
    "ControlClientError",
    "UnixSocketTransport",
    "encode_frame",
    "read_frame",
    "PROTOCOL",
    "API_MAJOR",
    "API_MINOR",
    "JOB_KINDS",
    "ERROR_CODES",
]

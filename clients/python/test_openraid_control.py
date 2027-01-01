import io
import json
import unittest

from openraid_control import (
    API_MAJOR,
    API_MINOR,
    Client,
    ControlClientError,
    encode_frame,
    read_frame,
)


class FakeTransport:
    def __init__(self, responder):
        self.requests = []
        self.responder = responder

    def exchange(self, request_json):
        request = json.loads(request_json)
        self.requests.append(request)
        return json.dumps(self.responder(request))


class GeneratedClientTests(unittest.TestCase):
    def test_frame_roundtrip_and_errors(self):
        frame = encode_frame('{"ok":true}')
        self.assertEqual(read_frame(io.BytesIO(frame)), '{"ok":true}')
        with self.assertRaises(ControlClientError):
            encode_frame("")
        with self.assertRaises(ControlClientError):
            read_frame(io.BytesIO(b"\x00\x00\x00\x00"))
        with self.assertRaises(ControlClientError):
            read_frame(io.BytesIO(b"\x05\x00"))
        with self.assertRaises(ControlClientError):
            read_frame(io.BytesIO(b"\xff\xff\xff\xff"))

    def test_client_methods_and_correlation_ids(self):
        def responder(request):
            return {"id": request["id"], "ok": True, "result": {"seen": request["method"]}}

        transport = FakeTransport(responder)
        client = Client(transport)
        self.assertEqual(client.capabilities(), {"seen": {"type": "capabilities"}})
        result = client.create_job(
            array_uuid="01010101010101010101010101010101",
            kind="scrub",
            total_units=10,
            throttle=None,
            now_ms=5,
        )
        self.assertEqual(result["seen"]["type"], "create_job")
        self.assertNotIn("API", result)
        self.assertEqual(transport.requests[0]["id"], 1)
        self.assertEqual(transport.requests[0]["api"], {"major": API_MAJOR, "minor": API_MINOR})
        self.assertEqual(transport.requests[1]["id"], 2)
        self.assertEqual(
            transport.requests[1]["method"],
            {
                "type": "create_job",
                "array_uuid": "01010101010101010101010101010101",
                "kind": "scrub",
                "total_units": 10,
                "throttle": None,
                "now_ms": 5,
            },
        )
        client.list_jobs()
        client.report_progress(job=3, completed_units=7, now_ms=9)
        self.assertEqual(transport.requests[2]["method"], {"type": "list_jobs"})
        self.assertEqual(
            transport.requests[3]["method"],
            {
                "type": "report_progress",
                "job": 3,
                "completed_units": 7,
                "now_ms": 9,
            },
        )
        self.assertEqual(
            [request["id"] for request in transport.requests], [1, 2, 3, 4]
        )

    def test_client_returns_error_response_and_checks_ids(self):
        transport = FakeTransport(
            lambda request: {
                "id": request["id"],
                "ok": False,
                "error": {"code": "not_found", "message": "missing"},
            }
        )
        client = Client(transport)
        response = client.get_job(job=99)
        self.assertFalse(response["ok"])
        self.assertEqual(response["error"]["code"], "not_found")

        bad_transport = FakeTransport(
            lambda request: {"id": request["id"] + 100, "ok": True, "result": None}
        )
        with self.assertRaises(ControlClientError):
            Client(bad_transport).capabilities()


if __name__ == "__main__":
    unittest.main()

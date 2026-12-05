"""MLX models cross the mesh as Ollama's do (BaudeInternal#528): this machine's MLX provider is told to the mesh as one
that serves HTTP (its one server's API), so another member runs its models through its Proxy; a request from the
mesh counts as one of the server's users while it runs (started for it if no chat here has), and leaves after."""
import base64
import http.server
import json
import os
import sys
import tempfile
import threading
import types
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

from baudelib import mesh, mlxserver, models as modelslib, providers  # noqa: E402

MLX = {"id": "mlx", "name": "MLX", "error": None, "models": [
    {"value": "mlx-qwen3-4b", "resolvedModel": "mlx-community/Qwen3-4B-4bit", "displayName": "Qwen3 4B",
     "supportsEffort": True, "provider": "mlx", "providerName": "MLX"}]}


class Gate(http.server.BaseHTTPRequestHandler):
    """The MLX server's gate, as a stand-in: what it's asked, and whose users were in while it was."""
    asked, users_then = [], []

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        Gate.asked.append((self.path, body["model"]))
        Gate.users_then.append(set(Users.now))
        said = json.dumps({"choices": [{"message": {"content": "hi"}}]}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)

    def log_message(self, *_):
        pass


class Users:
    now, ever, fail = set(), [], None

    @staticmethod
    def join(user=None, said=None, cancelled=None):
        Users.ever.append(user)
        Users.now.add(user)
        if Users.fail:
            raise RuntimeError(Users.fail)

    @staticmethod
    def leave(user=None):
        Users.now.discard(user)


class Conn:
    def __init__(self):
        self.sent = []

    def send(self, msg):
        self.sent.append(msg)


def here(provider):
    """What Mesh._infer asks of the mesh it's on: this machine's providers, and its name."""
    me = types.SimpleNamespace(local=[provider], server=types.SimpleNamespace(me={"name": "Lab"}))
    me._forward = types.MethodType(mesh.Mesh._forward, me)
    return me


class PublishedTest(unittest.TestCase):
    def test_mlx_is_told_to_the_mesh_as_serving_http(self):
        with mock.patch.object(providers, "found", return_value=[MLX]):
            [p] = providers.local_providers()
        self.assertEqual(p["base_url"], mlxserver.base_url())
        self.assertTrue(mesh.published(p)["http"])
        [m] = p["models"]
        self.assertEqual(m["id"], "mlx-community/Qwen3-4B-4bit")  # (what its server loads it by)
        self.assertEqual(m["window"], modelslib.MLX_WINDOW)


class InferTest(unittest.TestCase):
    def setUp(self):
        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Gate)
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()
        self.addCleanup(self.httpd.server_close)
        self.addCleanup(self.httpd.shutdown)
        Gate.asked, Gate.users_then = [], []
        Users.now, Users.ever, Users.fail = set(), [], None
        for name in ("join", "leave"):
            patcher = mock.patch.object(mlxserver, name, getattr(Users, name))
            patcher.start()
            self.addCleanup(patcher.stop)
        self.mlx = {"id": "mlx", "kind": "mlx", "name": "MLX",
                    "base_url": f"http://127.0.0.1:{self.httpd.server_address[1]}/v1",
                    "models": [{"value": "mlx-qwen3-4b", "id": "mlx-community/Qwen3-4B-4bit"}]}

    def infer(self, method="POST", model="mlx-community/Qwen3-4B-4bit"):
        conn = Conn()
        body = base64.b64encode(json.dumps({"model": model}).encode()).decode()
        mesh.Mesh._infer(here(self.mlx), conn, {"req": 1, "provider": "mlx", "method": method,
                                                "path": "/chat/completions", "body": body,
                                                "headers": {"Content-Type": "application/json"}})
        return conn.sent

    def test_a_request_from_the_mesh_is_a_user_of_the_server_while_it_runs(self):
        sent = self.infer()
        self.assertEqual([m["op"] for m in sent], ["infer_head", "infer_data", "infer_end"])
        self.assertEqual(sent[0]["status"], 200)
        self.assertEqual(Gate.asked, [("/v1/chat/completions", "mlx-community/Qwen3-4B-4bit")])
        [user] = Users.ever
        self.assertEqual(Gate.users_then, [{user}])
        self.assertEqual(Users.now, set())  # (and left once it's answered)

    def test_a_server_that_cant_start_is_the_request_s_error(self):
        Users.fail = "mlx_vlm.server isn't installed"
        sent = self.infer()
        self.assertEqual([m["op"] for m in sent], ["error"])
        self.assertIn(Users.fail, sent[0]["error"])
        self.assertEqual(Users.now, set())
        self.assertEqual(Gate.asked, [])

    def test_a_model_it_hasnt_told_of_doesnt_start_the_server(self):
        sent = self.infer(model="mlx-community/Something-Else")
        self.assertEqual([m["op"] for m in sent], ["error"])
        self.assertEqual((Users.ever, Gate.asked), ([], []))

    def test_a_look_doesnt_start_the_server(self):
        self.infer("GET")
        self.assertEqual(Users.ever, [])


class UsersTest(unittest.TestCase):
    def test_a_process_s_several_users_count_and_a_dead_one_s_are_cleared(self):
        with tempfile.TemporaryDirectory() as d, \
                mock.patch.object(mlxserver, "run_dir", lambda *parts: os.path.join(d, *parts)):
            os.makedirs(os.path.join(d, "users"))
            for name in (str(os.getpid()), f"{os.getpid()}-mesh1", f"{os.getpid()}-mesh2", "999999999-mesh3"):
                open(os.path.join(d, "users", name), "w").close()
            with mlxserver.run_lock():
                self.assertEqual(mlxserver.users(), 3)
            mlxserver.leave("mesh1")
            mlxserver.leave()
            with mlxserver.run_lock():
                self.assertEqual(mlxserver.users(), 1)
            self.assertEqual(os.listdir(os.path.join(d, "users")), [f"{os.getpid()}-mesh2"])


if __name__ == "__main__":
    unittest.main()
